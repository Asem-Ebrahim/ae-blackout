//! Reads nginx configuration: directives, blocks and their lines.

#[derive(Debug, Clone)]
pub struct Directive {
    pub line: usize,
    pub name: String,
    pub args: Vec<String>,
    pub block: Vec<Directive>,
}

pub fn parse(text: &str) -> Result<Vec<Directive>, String> {
    let mut stack: Vec<Directive> = vec![];
    let mut top = vec![];
    let mut words: Vec<(usize, String)> = vec![];
    fn make(words: &mut Vec<(usize, String)>) -> Option<Directive> {
        let mut it = std::mem::take(words).into_iter();
        let (line, name) = it.next()?;
        let args = it.map(|w| w.1).collect();
        Some(Directive {
            line,
            name,
            args,
            block: vec![],
        })
    }
    for (line, token) in tokens(text)? {
        match token {
            Token::Word(w) => words.push((line, w)),
            Token::End => {
                if let Some(d) = make(&mut words) {
                    match stack.last_mut() {
                        Some(p) => p.block.push(d),
                        None => top.push(d),
                    }
                }
            }
            Token::Open => {
                let d = make(&mut words).ok_or(format!("line {line}: a block has no name"))?;
                stack.push(d);
            }
            Token::Close => {
                if !words.is_empty() {
                    return Err(format!("line {}: a semicolon is missing", words[0].0));
                }
                let d = stack
                    .pop()
                    .ok_or(format!("line {line}: there is a }} too many"))?;
                match stack.last_mut() {
                    Some(p) => p.block.push(d),
                    None => top.push(d),
                }
            }
        }
    }
    if let Some(d) = stack.last() {
        return Err(format!("line {}: {} is never closed", d.line, d.name));
    }
    if let Some(w) = words.first() {
        return Err(format!("line {}: a semicolon is missing", w.0));
    }
    Ok(top)
}

enum Token {
    Word(String),
    Open,
    Close,
    End,
}

fn tokens(text: &str) -> Result<Vec<(usize, Token)>, String> {
    let mut out = vec![];
    let mut line = 1;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\n' => line += 1,
            c if c.is_whitespace() => {}
            '#' => while chars.next_if(|c| *c != '\n').is_some() {},
            ';' => out.push((line, Token::End)),
            '{' => out.push((line, Token::Open)),
            '}' => out.push((line, Token::Close)),
            '"' | '\'' => {
                let start = line;
                let mut w = String::new();
                loop {
                    match chars.next() {
                        None => return Err(format!("line {start}: a quote is never closed")),
                        Some('\\') => w.extend(chars.next()),
                        Some(q) if q == c => break,
                        Some(x) => {
                            line += usize::from(x == '\n');
                            w.push(x);
                        }
                    }
                }
                out.push((start, Token::Word(w)));
            }
            c => {
                let mut w = String::from(c);
                while let Some(&x) = chars.peek() {
                    if x == '{' && w.ends_with('$') {
                        // ${name} is part of a word and not a block.
                        while let Some(y) = chars.next_if(|y| *y != '}' && *y != '\n') {
                            w.push(y);
                        }
                        w.extend(chars.next_if_eq(&'}'));
                    } else if x.is_whitespace() || "{};".contains(x) {
                        break;
                    } else {
                        w.push(x);
                        chars.next();
                    }
                }
                out.push((line, Token::Word(w)));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_blocks_words_and_lines() {
        let d = parse(
            "# hi\nhttp {\n  server { listen 80; location ~ \\.php$ { return 200 \"a;b\"; } }\n}\n",
        )
        .unwrap();
        let server = &d[0].block[0];
        assert_eq!((d[0].line, server.line), (2, 3));
        assert_eq!(server.block[1].args, ["~", "\\.php$"]);
        assert_eq!(server.block[1].block[0].args, ["200", "a;b"]);
    }

    #[test]
    fn reads_variables() {
        let d = parse("proxy_pass http://${host}:80/a;\nproxy_set_header Host $host;").unwrap();
        assert_eq!(d[0].args, ["http://${host}:80/a"]);
        assert_eq!(d[1].args, ["Host", "$host"]);
    }

    #[test]
    fn explains_mistakes() {
        assert!(parse("http {").unwrap_err().contains("never closed"));
        assert!(parse("listen 80").unwrap_err().contains("semicolon"));
        assert!(parse("}").is_err());
    }
}
