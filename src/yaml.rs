//! A YAML tree that remembers which line everything came from.

use std::collections::HashMap;
use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser};
use yaml_rust2::scanner::Marker;

#[derive(Clone, Debug)]
pub struct Node {
    pub line: usize,
    pub col: usize,
    pub kind: Kind,
}

#[derive(Clone, Debug)]
pub enum Kind {
    Text(String),
    List(Vec<Node>),
    Map(Vec<(Node, Node)>),
}

impl Node {
    pub fn text(&self) -> Option<&str> {
        match &self.kind {
            Kind::Text(s) => Some(s),
            _ => None,
        }
    }

    pub fn list(&self) -> &[Node] {
        match &self.kind {
            Kind::List(v) => v,
            _ => &[],
        }
    }

    pub fn entries(&self) -> &[(Node, Node)] {
        match &self.kind {
            Kind::Map(v) => v,
            _ => &[],
        }
    }

    /// Follows map keys, such as `["deploy", "replicas"]`.
    pub fn get(&self, path: &[&str]) -> Option<&Node> {
        let mut at = self;
        for key in path {
            at = at
                .entries()
                .iter()
                .find(|(k, _)| k.text() == Some(key))
                .map(|(_, v)| v)?;
        }
        Some(at)
    }
}

enum Open {
    List(usize, usize, usize, Vec<Node>),
    Map(usize, usize, usize, Vec<(Node, Node)>, Option<Node>),
}

#[derive(Default)]
struct Builder {
    open: Vec<Open>,
    anchors: HashMap<usize, Node>,
    root: Option<Node>,
    /// Nodes made so far. Nested aliases can grow without limit, so this is capped.
    size: usize,
}

const MAX_NODES: usize = 200_000;

fn count(n: &Node) -> usize {
    1 + match &n.kind {
        Kind::Text(_) => 0,
        Kind::List(v) => v.iter().map(count).sum(),
        Kind::Map(v) => v.iter().map(|(a, b)| count(a) + count(b)).sum(),
    }
}

impl Builder {
    fn add(&mut self, node: Node, anchor: usize) {
        if anchor > 0 {
            self.anchors.insert(anchor, node.clone());
        }
        match self.open.last_mut() {
            Some(Open::List(_, _, _, items)) => items.push(node),
            Some(Open::Map(_, _, _, items, key)) => match key.take() {
                None => *key = Some(node),
                Some(k) if k.text() == Some("<<") => {
                    // Merged keys never replace ones that are already written.
                    let sources = match node.kind {
                        Kind::List(v) => v,
                        _ => vec![node],
                    };
                    for s in sources {
                        for (k, v) in s.entries() {
                            if !items.iter().any(|(have, _)| have.text() == k.text()) {
                                items.push((k.clone(), v.clone()));
                            }
                        }
                    }
                }
                Some(k) => {
                    items.retain(|(have, _)| have.text().is_none() || have.text() != k.text());
                    items.push((k, node));
                }
            },
            None => {
                self.root.get_or_insert(node);
            }
        }
    }
}

impl MarkedEventReceiver for Builder {
    fn on_event(&mut self, event: Event, mark: Marker) {
        let (line, col) = (mark.line(), mark.col());
        if self.size > MAX_NODES {
            return;
        }
        self.size += 1;
        match event {
            Event::Scalar(text, _, anchor, _) => {
                let kind = Kind::Text(text);
                self.add(Node { line, col, kind }, anchor);
            }
            Event::Alias(id) => {
                if let Some(mut n) = self.anchors.get(&id).cloned() {
                    self.size += count(&n);
                    if self.size <= MAX_NODES {
                        n.line = line;
                        self.add(n, 0);
                    }
                }
            }
            Event::SequenceStart(anchor, _) => {
                self.open.push(Open::List(anchor, line, col, vec![]))
            }
            Event::MappingStart(anchor, _) => {
                self.open.push(Open::Map(anchor, line, col, vec![], None))
            }
            Event::SequenceEnd | Event::MappingEnd => {
                let (anchor, line, col, kind) = match self.open.pop() {
                    Some(Open::List(a, l, c, v)) => (a, l, c, Kind::List(v)),
                    Some(Open::Map(a, l, c, v, _)) => (a, l, c, Kind::Map(v)),
                    None => return,
                };
                self.add(Node { line, col, kind }, anchor);
            }
            _ => {}
        }
    }
}

pub fn parse(text: &str) -> Result<Node, String> {
    let mut b = Builder::default();
    Parser::new_from_str(text)
        .load(&mut b, false)
        .map_err(|e| format!("line {}: {}", e.marker().line(), e.info()))?;
    if b.size > MAX_NODES {
        return Err("the file is too large".into());
    }
    b.root.ok_or_else(|| "the file is empty".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_lines_and_merges_anchors() {
        let n = parse("x: &a\n  restart: always\n  n: 1\ns:\n  <<: *a\n  n: 2\n").unwrap();
        assert_eq!(n.get(&["s", "restart"]).unwrap().text(), Some("always"));
        assert_eq!(n.get(&["s", "n"]).unwrap().text(), Some("2"));
        assert_eq!(n.get(&["s", "n"]).unwrap().line, 6);
    }

    #[test]
    fn refuses_alias_bombs() {
        let mut s = String::from("a0: &a0 [x, x, x, x, x, x, x, x, x]\n");
        for i in 1..12 {
            let refs = vec![format!("*a{}", i - 1); 9].join(", ");
            s += &format!("a{i}: &a{i} [{refs}]\n");
        }
        assert!(parse(&s).is_err());
    }
}
