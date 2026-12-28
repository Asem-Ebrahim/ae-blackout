//! Finds lines that are likely to cause trouble, and proposes changes.

use crate::model::{File, Place, Role, Service, System};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Level {
    /// Can turn a small fault into an outage.
    Risk,
    Warning,
    Note,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Level::Risk => "risk",
            Level::Warning => "warning",
            Level::Note => "note",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// Changes the value at a place.
    Replace(Place, String),
    /// Adds lines below a line.
    Insert(usize, usize, String),
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub level: Level,
    pub title: String,
    pub why: String,
    pub place: Place,
    pub edits: Vec<Edit>,
}

pub fn time(ms: f64) -> String {
    if ms >= 1000.0 {
        let s = (ms / 100.0).round() / 10.0;
        format!("{s}s")
    } else {
        format!("{}ms", ms.round())
    }
}

/// Writes a time in the same form as the one it replaces.
fn like(raw: &str, ms: f64) -> String {
    let raw = raw.trim();
    match raw.parse::<f64>() {
        Ok(old) if old >= 1000.0 => format!("{}", ms.round()),
        Ok(_) => format!("{}", (ms / 1000.0).floor().max(1.0)),
        Err(_) if ms % 1000.0 == 0.0 => format!("{}s", ms / 1000.0),
        Err(_) => format!("{}ms", ms.round()),
    }
}

fn insert_key(s: &Service, text: &str) -> Edit {
    let pad = " ".repeat(s.indent);
    let lines: Vec<String> = text.lines().map(|l| format!("{pad}{l}")).collect();
    Edit::Insert(s.place.file, s.place.line, lines.join("\n"))
}

pub fn check(system: &System) -> Vec<Finding> {
    let mut out = vec![];
    let all = &system.services;
    let mut add = |level, title: String, why: String, place: &Place, edits: Vec<Edit>| {
        out.push(Finding {
            level,
            title,
            why,
            place: place.clone(),
            edits,
        });
    };

    // Which services a visitor's request passes through.
    let mut reached = vec![false; all.len()];
    let mut todo = system.entry.clone();
    while let Some(i) = todo.pop() {
        if !std::mem::replace(&mut reached[i], true) {
            todo.extend(all[i].edges.iter().map(|e| e.to));
        }
    }

    for (d, db) in all.iter().enumerate() {
        let Some(max) = &db.max_connections else {
            continue;
        };
        let users: Vec<(&Service, u32, Option<&Place>)> = all
            .iter()
            .flat_map(|s| {
                s.edges.iter().filter(|e| e.to == d).filter_map(move |e| {
                    let p = e.pool.as_ref()?;
                    Some((s, p.value * s.replicas.value, p.place.as_ref()))
                })
            })
            .collect();
        let total: u32 = users.iter().map(|u| u.1).sum();
        let limit = max.value * db.replicas.value;
        if total <= limit {
            continue;
        }
        let Some(biggest) = users.iter().max_by_key(|u| u.1) else {
            continue;
        };
        let others = total - biggest.1;
        let share = (limit * 9 / 10).saturating_sub(others) / biggest.0.replicas.value;
        let edits = match biggest.2 {
            Some(p) if share > 0 => vec![Edit::Replace(p.clone(), share.to_string())],
            _ => vec![],
        };
        add(
            Level::Risk,
            format!("{} can open {total} connections, and {} accepts {limit}", biggest.0.name, db.name),
            format!(
                "Under load, {} refuses the rest and those requests fail. {} copies of {} each keep up to {} open.",
                db.name,
                biggest.0.replicas.value,
                biggest.0.name,
                biggest.1 / biggest.0.replicas.value
            ),
            biggest.2.unwrap_or(&biggest.0.place),
            edits,
        );
    }

    for (i, s) in all.iter().enumerate() {
        for e in &s.edges {
            let to = &all[e.to];
            let limit = e.timeout_ms.as_ref();
            if limit.is_none() && reached[i] && s.role == Role::App && to.role != Role::Queue {
                add(
                    Level::Warning,
                    format!("{} has no time limit for {}", s.name, to.name),
                    format!(
                        "If {} gets slow, requests wait until every worker of {} is busy, and then nothing is answered. Set one in your code, or in a variable with TIMEOUT in its name so that it can be checked here.",
                        to.name, s.name
                    ),
                    &e.line,
                    vec![],
                );
            }
        }
        // The caller that gives up first decides how long this service may take.
        let outer = all
            .iter()
            .flat_map(|c| c.edges.iter().map(move |e| (c, e)))
            .filter(|(_, e)| e.to == i)
            .filter_map(|(c, e)| Some((c, e.timeout_ms.as_ref()?.value)))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((caller, outer)) = outer else {
            continue;
        };
        for inner in &s.edges {
            let Some(t) = &inner.timeout_ms else { continue };
            let tries = f64::from(inner.retries.value + 1);
            let worst = t.value * tries;
            if worst <= outer {
                continue;
            }
            let target = &all[inner.to].name;
            let new = (outer * 0.8 / tries / 100.0).floor() * 100.0;
            let edits = match &t.place {
                Some(p) if new >= 100.0 => vec![Edit::Replace(p.clone(), like(&p.raw, new))],
                _ => vec![],
            };
            add(
                Level::Risk,
                format!(
                    "{} waits up to {} for {target}, but {} gives up after {}",
                    s.name,
                    time(worst),
                    caller.name,
                    time(outer)
                ),
                format!(
                    "{} keeps working on answers nobody is waiting for. When {target} is slow, that work fills it up.",
                    s.name
                ),
                t.place.as_ref().unwrap_or(&inner.line),
                edits,
            );
        }
    }

    // Attempts multiply along the way.
    let mut worst: Option<(u32, Vec<(usize, usize)>)> = None;
    fn follow(
        all: &[Service],
        at: usize,
        product: u32,
        path: &mut Vec<(usize, usize)>,
        worst: &mut Option<(u32, Vec<(usize, usize)>)>,
    ) {
        if path.len() > 6 {
            return;
        }
        for (n, e) in all[at].edges.iter().enumerate() {
            let p = product.saturating_mul(e.retries.value + 1);
            path.push((at, n));
            if p >= 4 && worst.as_ref().map_or(true, |w| p > w.0) {
                *worst = Some((p, path.clone()));
            }
            follow(all, e.to, p, path, worst);
            path.pop();
        }
    }
    for e in &system.entry {
        follow(all, *e, 1, &mut vec![], &mut worst);
    }
    if let Some((times, path)) = worst {
        let steps: Vec<String> = path
            .iter()
            .filter(|(s, e)| all[*s].edges[*e].retries.value > 0)
            .map(|(s, e)| {
                let e = &all[*s].edges[*e];
                format!(
                    "{} asks {} up to {} times",
                    all[*s].name,
                    all[e.to].name,
                    e.retries.value + 1
                )
            })
            .collect();
        let last = path[path.len() - 1];
        let target = &all[all[last.0].edges[last.1].to].name;
        // Only one place should retry. Keep the first one and stop the others.
        let mut written: Vec<&Place> = path
            .iter()
            .map(|(s, e)| &all[*s].edges[*e].retries)
            .filter(|r| r.value > 0)
            .filter_map(|r| r.place.as_ref())
            .collect();
        written.dedup();
        let place = written
            .last()
            .copied()
            .unwrap_or(&all[last.0].edges[last.1].line);
        let edits = written
            .last()
            .map(|p| {
                let key = p.key.to_ascii_uppercase();
                let one =
                    key.contains("TRIES") && !key.contains("RETRIES") || key.contains("ATTEMPTS");
                Edit::Replace((*p).clone(), if one { "1" } else { "0" }.into())
            })
            .into_iter()
            .collect();
        add(
            Level::Risk,
            format!("One failed request can reach {target} {times} times"),
            format!(
                "{}. When {target} struggles, the retries multiply its load and keep it down.",
                steps.join(", ")
            ),
            place,
            edits,
        );
    }

    for (i, s) in all.iter().enumerate() {
        let on_path = reached[i];
        if !s.restart && s.image != "scratch" {
            add(
                if on_path { Level::Risk } else { Level::Warning },
                format!("Nothing restarts {} after a crash", s.name),
                "It stays down until somebody starts it by hand.".into(),
                &s.place,
                vec![insert_key(s, "restart: unless-stopped")],
            );
        }
        if s.role == Role::App && on_path && s.replicas.value == 1 {
            // Two copies cannot share a container name or a port on the host.
            let can = !s.fixed_name && s.public.is_none() && !s.has_deploy && !s.volume;
            let edits = if can {
                vec![insert_key(s, "deploy:\n  replicas: 2")]
            } else {
                vec![]
            };
            add(
                Level::Note,
                format!("There is only one copy of {}", s.name),
                "Every restart and every update is a short outage. A second copy needs an app that keeps no files or sessions of its own.".into(),
                &s.place,
                edits,
            );
        }
        if let (Role::Database | Role::Cache | Role::Queue, Some(p)) = (s.role, &s.public) {
            let edits = if p.raw.contains(':')
                && !p.raw.contains("${")
                && p.raw.matches(':').count() == 1
            {
                vec![Edit::Replace(p.clone(), format!("127.0.0.1:{}", p.raw))]
            } else {
                vec![]
            };
            add(
                Level::Risk,
                format!("{} can be reached from outside", s.name),
                "Docker opens this port on every network, and usually past the firewall. Other services here do not need it.".into(),
                p,
                edits,
            );
        }
        if s.role == Role::Database && !s.volume {
            add(
                Level::Risk,
                format!("{} keeps its data inside the container", s.name),
                "The data is deleted together with the container. Add a volume for its data folder.".into(),
                &s.place,
                vec![],
            );
        }
        for (name, ready, place) in &s.after {
            let Some(other) = all.iter().find(|o| &o.name == name) else {
                add(
                    Level::Warning,
                    format!("{} depends on {name}, which does not exist here", s.name),
                    "Docker Compose refuses to start with this.".into(),
                    place,
                    vec![],
                );
                continue;
            };
            if !ready && matches!(other.role, Role::Database | Role::Queue) {
                add(
                    Level::Warning,
                    format!("{} does not wait until {name} is ready", s.name),
                    format!(
                        "depends_on only waits for the start. Use \"condition: service_healthy\"{}.",
                        if other.health {
                            String::new()
                        } else {
                            format!(" and give {name} a healthcheck")
                        }
                    ),
                    place,
                    vec![],
                );
            }
        }
    }

    // One note for all services, because these are usually fixed together.
    let mut group = |title: &str, why: &str, miss: &dyn Fn(usize, &Service) -> bool| {
        let found: Vec<&Service> = all
            .iter()
            .enumerate()
            .filter(|(i, s)| miss(*i, s))
            .map(|(_, s)| s)
            .collect();
        let Some(first) = found.first() else { return };
        let names: Vec<&str> = found.iter().map(|s| s.name.as_str()).collect();
        add(
            Level::Note,
            format!("{title}: {}", names.join(", ")),
            why.into(),
            &first.place,
            vec![],
        );
    };
    group(
        "No healthcheck",
        "A copy that hangs without crashing goes unnoticed.",
        &|i, s| s.role == Role::App && reached[i] && !s.health,
    );
    group(
        "No memory limit",
        "One leak can take the whole server down with it.",
        &|_, s| !s.memory,
    );
    group(
        "No fixed version",
        "The next pull may bring a different one. Write the version that you tested.",
        &|_, s| {
            let tag = s.image.rsplit('/').next().unwrap_or("");
            !s.image.is_empty()
                && !s.image.contains('@')
                && (!tag.contains(':') || tag.ends_with(":latest"))
        },
    );
    out.sort_by_key(|f| f.level);
    out
}

/// Applies changes to the text of the files.
pub fn apply(files: &[File], edits: &[Edit]) -> Vec<File> {
    let mut out: Vec<(String, Vec<String>, bool)> = files
        .iter()
        .map(|f| {
            let lines = f.text.lines().map(String::from).collect();
            (f.name.clone(), lines, f.text.ends_with('\n'))
        })
        .collect();
    for e in edits {
        if let Edit::Replace(p, to) = e {
            let Some(line) = out[p.file].1.get_mut(p.line.wrapping_sub(1)) else {
                continue;
            };
            let after = line.find(&p.key).map_or(0, |a| a + p.key.len());
            if let Some(at) = line[after..].find(&p.raw) {
                line.replace_range(after + at..after + at + p.raw.len(), to);
            }
        }
    }
    // From the bottom up, so that line numbers above stay right.
    let mut inserts: Vec<_> = edits
        .iter()
        .filter_map(|e| match e {
            Edit::Insert(file, line, text) => Some((*file, *line, text)),
            _ => None,
        })
        .collect();
    inserts.sort_by_key(|i| std::cmp::Reverse(i.1));
    for (file, line, text) in inserts {
        let lines = &mut out[file].1;
        lines.insert(line.min(lines.len()), text.clone());
    }
    out.into_iter()
        .map(|(name, lines, end)| File {
            name,
            text: lines.join("\n") + if end { "\n" } else { "" },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::read;

    fn shop() -> Vec<File> {
        let file = |name: &str, text: &str| File {
            name: name.into(),
            text: text.into(),
        };
        vec![
            file("compose.yml", include_str!("../examples/shop/compose.yml")),
            file("nginx.conf", include_str!("../examples/shop/nginx.conf")),
        ]
    }

    #[test]
    fn changes_only_what_they_name() {
        let files = shop();
        let found = check(&read(&files).unwrap());
        for f in found.iter().filter(|f| !f.edits.is_empty()) {
            let new = apply(&files, &f.edits);
            let changed: usize = files
                .iter()
                .zip(&new)
                .map(
                    |(a, b)| match b.text.lines().count() - a.text.lines().count() {
                        0 => a
                            .text
                            .lines()
                            .zip(b.text.lines())
                            .filter(|(x, y)| x != y)
                            .count(),
                        added => added,
                    },
                )
                .sum();
            assert!((1..=2).contains(&changed), "{}: {changed} lines", f.title);
            read(&new).unwrap();
        }
    }

    #[test]
    fn fixing_everything_leaves_nothing_to_fix() {
        let files = shop();
        let edits = crate::all_edits(&check(&read(&files).unwrap()));
        let mut fixed = apply(&files, &edits);
        // A change can uncover the next one, such as a second copy that needs more connections.
        for _ in 0..3 {
            let next = crate::all_edits(&check(&read(&fixed).unwrap()));
            fixed = apply(&fixed, &next);
        }
        let left = check(&read(&fixed).unwrap());
        let risks: Vec<&String> = left
            .iter()
            .filter(|f| f.level == Level::Risk)
            .map(|f| &f.title)
            .collect();
        assert!(risks.is_empty(), "{risks:?}");
    }

    #[test]
    fn keeps_the_way_times_are_written() {
        assert_eq!(like("30s", 2000.0), "2s");
        assert_eq!(like("30s", 2500.0), "2500ms");
        assert_eq!(like("30000", 2000.0), "2000");
        assert_eq!(like("30", 2600.0), "2");
    }
}
