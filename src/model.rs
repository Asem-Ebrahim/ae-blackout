//! Turns configuration files into services and the connections between them.

use crate::nginx::{self, Directive};
use crate::yaml::{self, Node};

pub struct File {
    pub name: String,
    pub text: String,
}

/// Where a value is written, so that it can be shown and changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub file: usize,
    pub line: usize,
    pub key: String,
    pub raw: String,
}

#[derive(Clone, Debug)]
pub struct Set<T> {
    pub value: T,
    /// None when the value is a default and is not written anywhere.
    pub place: Option<Place>,
}

impl<T> Set<T> {
    fn default(value: T) -> Self {
        Set { value, place: None }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Proxy,
    App,
    Database,
    Cache,
    Queue,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Proxy => "proxy",
            Role::App => "app",
            Role::Database => "database",
            Role::Cache => "cache",
            Role::Queue => "queue",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Edge {
    pub to: usize,
    pub timeout_ms: Option<Set<f64>>,
    /// Extra attempts after the first one.
    pub retries: Set<u32>,
    /// Connections that each copy of the caller keeps open.
    pub pool: Option<Set<u32>>,
    /// A proxy sends each request to one group.
    pub group: usize,
    pub line: Place,
}

#[derive(Clone, Debug)]
pub struct Service {
    pub name: String,
    pub role: Role,
    pub image: String,
    pub place: Place,
    /// Spaces before the keys of this service.
    pub indent: usize,
    pub replicas: Set<u32>,
    pub restart: bool,
    pub health: bool,
    pub memory: bool,
    pub volume: bool,
    pub fixed_name: bool,
    pub has_deploy: bool,
    pub public: Option<Place>,
    /// Services that must be running first, and whether this one waits until they are ready.
    pub after: Vec<(String, bool, Place)>,
    /// Requests one copy handles at the same time.
    pub workers: Set<u32>,
    pub latency_ms: f64,
    /// Requests that may wait in line.
    pub backlog: u32,
    /// Databases refuse connections over this number.
    pub max_connections: Option<Set<u32>>,
    pub edges: Vec<Edge>,
}

pub struct System {
    pub services: Vec<Service>,
    /// Services that visitors reach directly.
    pub entry: Vec<usize>,
    /// Things the reader should know about how the files were understood.
    pub notes: Vec<String>,
}

pub const APP_LATENCY: f64 = 20.0;
pub const APP_WORKERS: u32 = 50;
pub const DB_POOL: u32 = 10;
pub const DB_ACTIVE: u32 = 16;

fn role(image: &str, name: &str) -> Role {
    let base = image.split('@').next().unwrap_or("");
    let base = base.rsplit('/').next().unwrap_or("");
    let base = base.split(':').next().unwrap_or("").to_ascii_lowercase();
    let word = if base.is_empty() {
        name.to_ascii_lowercase()
    } else {
        base
    };
    let any = |list: &[&str]| list.iter().any(|w| word.contains(w));
    if ["exporter", "admin", "backup", "commander", "insight", "ui"]
        .iter()
        .any(|w| word.ends_with(w))
    {
        Role::App
    } else if any(&["nginx", "traefik", "haproxy", "caddy", "envoy", "openresty"]) {
        Role::Proxy
    } else if any(&[
        "postgres",
        "postgis",
        "timescale",
        "mysql",
        "mariadb",
        "mongo",
        "cockroach",
        "mssql",
        "clickhouse",
        "elasticsearch",
        "opensearch",
    ]) {
        Role::Database
    } else if any(&["redis", "valkey", "memcached", "dragonfly", "keydb"]) {
        Role::Cache
    } else if any(&["rabbitmq", "kafka", "nats", "redpanda", "activemq"]) {
        Role::Queue
    } else {
        Role::App
    }
}

/// `${NAME:-value}` becomes `value`, and a variable without a default becomes empty.
fn expand(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(at) = rest.find("${") {
        out.push_str(&rest[..at]);
        let Some(end) = rest[at..].find('}') else {
            break;
        };
        let inner = &rest[at + 2..at + end];
        let default = inner.split_once(":-").or_else(|| inner.split_once('-'));
        out.push_str(default.map_or("", |d| d.1));
        rest = &rest[at + end + 1..];
    }
    out + rest
}

/// Reads "5s", "500ms", "1m30s" or a plain number, whose unit the name of the setting suggests.
pub fn duration_ms(value: &str, key: &str) -> Option<f64> {
    let v = value.trim();
    if let Ok(n) = v.parse::<f64>() {
        let key = key.to_ascii_uppercase();
        let ms =
            key.ends_with("MS") || key.contains("MILLI") || (!key.contains("SEC") && n >= 1000.0);
        return (n >= 0.0 && n.is_finite()).then_some(if ms { n } else { n * 1000.0 });
    }
    let mut total = 0.0;
    let mut rest = v;
    while !rest.is_empty() {
        let digits = rest.find(|c: char| !c.is_ascii_digit() && c != '.')?;
        let n: f64 = rest[..digits].parse().ok()?;
        rest = &rest[digits..];
        let letters = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        total += n * match &rest[..letters] {
            "ms" => 1.0,
            "s" | "sec" | "seconds" => 1000.0,
            "m" | "min" => 60_000.0,
            "h" => 3_600_000.0,
            _ => return None,
        };
        rest = rest[letters..].trim_start();
    }
    (total > 0.0).then_some(total)
}

/// Every host name mentioned in a value, such as a database address.
fn hosts(value: &str) -> Vec<&str> {
    value
        .split([',', ' ', ';'])
        .filter_map(|part| {
            let part = part.split_once("://").map_or(part, |p| p.1);
            let part = part.split(['/', '?']).next()?;
            let part = part.rsplit('@').next()?;
            part.split(':').next()
        })
        .filter(|h| !h.is_empty())
        .collect()
}

struct Env {
    key: String,
    value: String,
    place: Place,
}

fn environment(node: &Node, file: usize) -> Vec<Env> {
    let Some(env) = node.get(&["environment"]) else {
        return vec![];
    };
    let make = |key: &str, raw: &str, line: usize| Env {
        key: key.trim().to_ascii_uppercase(),
        value: expand(raw),
        place: Place {
            file,
            line,
            key: key.trim().into(),
            raw: raw.into(),
        },
    };
    let mut out: Vec<Env> = env
        .entries()
        .iter()
        .filter_map(|(k, v)| Some(make(k.text()?, v.text()?, k.line)))
        .collect();
    for item in env.list() {
        if let Some((k, v)) = item.text().and_then(|t| t.split_once('=')) {
            out.push(make(k, v, item.line));
        }
    }
    out
}

fn number(node: Option<&Node>, file: usize, key: &str) -> Option<Set<u32>> {
    let node = node?;
    let raw = node.text()?;
    let value = expand(raw).trim().parse().ok()?;
    Some(Set {
        value,
        place: Some(Place {
            file,
            line: node.line,
            key: key.into(),
            raw: raw.into(),
        }),
    })
}

/// "-c max_connections=200" or "--max-connections=200" in a command.
fn max_connections(node: &Node, file: usize) -> Option<Set<u32>> {
    let command = node.get(&["command"])?;
    let parts: Vec<(&str, usize)> = match command.text() {
        Some(t) => vec![(t, command.line)],
        None => command
            .list()
            .iter()
            .filter_map(|n| Some((n.text()?, n.line)))
            .collect(),
    };
    for (text, line) in parts {
        for key in ["max_connections", "max-connections", "maxConns"] {
            let Some(at) = text.find(key) else { continue };
            let raw: String = text[at + key.len()..]
                .trim_start_matches(['=', ' '])
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            if let Ok(value) = raw.parse() {
                let key = key.to_string();
                let place = Some(Place {
                    file,
                    line,
                    key,
                    raw,
                });
                return Some(Set { value, place });
            }
        }
    }
    None
}

fn is_yaml(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".yml") || n.ends_with(".yaml")
}

pub fn read(files: &[File]) -> Result<System, String> {
    let mut notes = vec![];
    let mut raw: Vec<(Service, Vec<Env>)> = vec![];
    let mut aliases: Vec<(String, usize)> = vec![];
    let mut configs = vec![];

    for (file, f) in files.iter().enumerate() {
        if f.text.trim().is_empty() {
            continue;
        }
        if !is_yaml(&f.name) {
            let parsed = nginx::parse(&f.text).map_err(|e| format!("{}, {e}", f.name))?;
            configs.push((file, parsed));
            continue;
        }
        let root = yaml::parse(&f.text).map_err(|e| format!("{}, {e}", f.name))?;
        let services = root
            .get(&["services"])
            .ok_or_else(|| format!("{} has no services.", f.name))?;
        for (key, node) in services.entries() {
            let Some(name) = key.text() else { continue };
            if raw.iter().any(|r| r.0.name == name) {
                notes.push(format!("{name} is written twice. The first one was used."));
                continue;
            }
            let at = raw.len();
            for path in [&["container_name"][..], &["hostname"]] {
                if let Some(t) = node.get(path).and_then(Node::text) {
                    aliases.push((t.into(), at));
                }
            }
            if node.get(&["env_file"]).is_some() {
                notes.push(format!(
                    "{name} also reads an env_file, which was not looked at."
                ));
            }
            if node.get(&["extends"]).is_some() {
                notes.push(format!(
                    "{name} extends another service, which was not followed."
                ));
            }
            let env = environment(node, file);
            raw.push((service(name, key, node, file, &env), env));
        }
    }
    if raw.is_empty() {
        return Err("No services were found. Add a Docker Compose file.".into());
    }
    if raw.len() > 60 {
        return Err("More than 60 services are not supported.".into());
    }

    let names: Vec<String> = raw.iter().map(|r| r.0.name.clone()).collect();
    let find = |host: &str| {
        names
            .iter()
            .position(|n| n == host)
            .or_else(|| aliases.iter().find(|a| a.0 == host).map(|a| a.1))
    };
    let roles: Vec<Role> = raw.iter().map(|r| r.0.role).collect();
    let replicas: Vec<u32> = raw.iter().map(|r| r.0.replicas.value).collect();

    for (from, (s, env)) in raw.iter_mut().enumerate() {
        for e in env.iter() {
            for host in hosts(&e.value) {
                match find(host) {
                    Some(to) if to != from && !s.edges.iter().any(|x| x.to == to) => {
                        s.edges.push(Edge {
                            to,
                            timeout_ms: None,
                            retries: Set::default(0),
                            pool: (roles[to] == Role::Database).then(|| Set::default(DB_POOL)),
                            group: to,
                            line: e.place.clone(),
                        });
                    }
                    _ => {}
                }
            }
        }
        client_settings(s, env, &roles, &names);
    }

    proxies(&mut raw, &configs, &find, &replicas, &mut notes);

    // Without better evidence, "depends_on" is taken as a connection.
    for (from, (s, _)) in raw.iter_mut().enumerate() {
        if s.role == Role::Proxy && !s.edges.is_empty() {
            continue;
        }
        for (name, _, place) in s.after.clone() {
            let Some(to) = find(&name) else { continue };
            if to == from || s.edges.iter().any(|x| x.to == to) {
                continue;
            }
            if s.role == Role::Proxy && matches!(roles[to], Role::Database | Role::Cache) {
                continue;
            }
            s.edges.push(Edge {
                to,
                timeout_ms: (s.role == Role::Proxy).then(|| Set::default(60_000.0)),
                retries: Set::default(0),
                pool: (roles[to] == Role::Database).then(|| Set::default(DB_POOL)),
                group: to,
                line: place,
            });
        }
    }

    let mut services: Vec<Service> = raw.into_iter().map(|r| r.0).collect();
    for s in &mut services {
        // A request asks the cache first, then the database, then other services.
        s.edges.sort_by_key(|e| match roles[e.to] {
            Role::Cache => 0,
            Role::Database => 1,
            Role::App | Role::Proxy => 2,
            Role::Queue => 3,
        });
    }
    let called: Vec<bool> = (0..services.len())
        .map(|i| services.iter().any(|s| s.edges.iter().any(|e| e.to == i)))
        .collect();
    let pick = |f: &dyn Fn(usize, &Service) -> bool| -> Vec<usize> {
        services
            .iter()
            .enumerate()
            .filter(|(i, s)| f(*i, s))
            .map(|(i, _)| i)
            .collect()
    };
    let mut entry = pick(&|i, s| s.role == Role::Proxy && !s.edges.is_empty() && !called[i]);
    if entry.is_empty() {
        entry = pick(&|i, s| s.role == Role::App && s.public.is_some() && !called[i]);
    }
    if entry.is_empty() {
        entry = pick(&|i, s| s.role == Role::App && !called[i]);
    }
    if entry.is_empty() {
        entry = pick(&|_, s| matches!(s.role, Role::App | Role::Proxy));
        entry.truncate(1);
    }
    if entry.is_empty() {
        return Err("No service here answers visitors, so there is nothing to simulate.".into());
    }
    Ok(System {
        services,
        entry,
        notes,
    })
}

fn service(name: &str, key: &Node, node: &Node, file: usize, env: &[Env]) -> Service {
    let place = |line: usize, key: &str| Place {
        file,
        line,
        key: key.into(),
        raw: String::new(),
    };
    let image = node
        .get(&["image"])
        .and_then(Node::text)
        .map(expand)
        .unwrap_or_default();
    let role = role(&image, name);
    let replicas = number(node.get(&["deploy", "replicas"]), file, "replicas")
        .or_else(|| number(node.get(&["scale"]), file, "scale"))
        .filter(|r| (1..=1000).contains(&r.value))
        .unwrap_or(Set::default(1));

    let mut after = vec![];
    if let Some(d) = node.get(&["depends_on"]) {
        for n in d.list() {
            if let Some(t) = n.text() {
                after.push((t.to_string(), false, place(n.line, t)));
            }
        }
        for (k, v) in d.entries() {
            if let Some(t) = k.text() {
                let ready = v.get(&["condition"]).and_then(Node::text) == Some("service_healthy");
                after.push((t.to_string(), ready, place(k.line, t)));
            }
        }
    }

    let hint = |key: &str| {
        node.get(&["x-blackout", key])
            .and_then(Node::text)
            .and_then(|t| t.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
    };
    let mut workers = Set::default(match role {
        Role::Proxy => 1024,
        Role::App => APP_WORKERS,
        Role::Database => DB_ACTIVE,
        Role::Cache | Role::Queue => 64,
    });
    if role == Role::App {
        // Processes and threads multiply when both are given.
        let get = |names: &[&str]| {
            env.iter()
                .find(|e| names.contains(&e.key.as_str()))
                .and_then(|e| Some((e.value.trim().parse::<u32>().ok()?, e)))
                .filter(|(n, _)| (1..=10_000).contains(n))
        };
        let processes = get(&[
            "WEB_CONCURRENCY",
            "WORKERS",
            "GUNICORN_WORKERS",
            "UVICORN_WORKERS",
        ]);
        let threads = get(&[
            "THREADS",
            "RAILS_MAX_THREADS",
            "GUNICORN_THREADS",
            "MAX_THREADS",
        ]);
        if let Some((n, e)) = threads.as_ref().or(processes.as_ref()) {
            let others = if threads.is_some() {
                processes.as_ref().map_or(1, |p| p.0)
            } else {
                1
            };
            workers = Set {
                value: (n * others).min(100_000),
                place: Some(e.place.clone()),
            };
        }
    }
    if let Some(n) = hint("workers") {
        workers = Set::default(n.min(100_000.0) as u32);
    }
    let latency_ms = hint("latency_ms").unwrap_or(match role {
        Role::Proxy => 1.0,
        Role::App => APP_LATENCY,
        Role::Database => 5.0,
        Role::Cache => 1.0,
        Role::Queue => 2.0,
    });
    let max = (role == Role::Database).then(|| {
        let default = if image.contains("mysql") || image.contains("mariadb") {
            151
        } else if image.contains("mongo") {
            1000
        } else {
            100
        };
        max_connections(node, file).unwrap_or(Set::default(default))
    });

    let restart = match node.get(&["restart"]).and_then(Node::text) {
        Some(r) => r != "no",
        None => node
            .get(&["deploy", "restart_policy"])
            .is_some_and(|p| p.get(&["condition"]).and_then(Node::text) != Some("none")),
    };
    let public = node.get(&["ports"]).and_then(|p| {
        p.list().iter().find_map(|n| match n.text() {
            Some(t) if t.starts_with("127.0.0.1:") || t.starts_with("[::1]:") => None,
            Some(t) => Some(Place {
                file,
                line: n.line,
                key: String::new(),
                raw: t.into(),
            }),
            None if n.get(&["published"]).is_some() => {
                let local = n.get(&["host_ip"]).and_then(Node::text) == Some("127.0.0.1");
                (!local).then(|| place(n.line, "published"))
            }
            None => None,
        })
    });
    let health = node
        .get(&["healthcheck"])
        .is_some_and(|h| h.get(&["disable"]).and_then(Node::text) != Some("true"));
    Service {
        name: name.into(),
        role,
        place: Place {
            file,
            line: key.line,
            key: name.into(),
            raw: String::new(),
        },
        indent: node.entries().first().map_or(4, |(k, _)| k.col),
        replicas,
        restart,
        health,
        memory: node.get(&["mem_limit"]).is_some()
            || node
                .get(&["deploy", "resources", "limits", "memory"])
                .is_some(),
        volume: node.get(&["volumes"]).is_some_and(|v| !v.list().is_empty()),
        fixed_name: node.get(&["container_name"]).is_some(),
        has_deploy: node.get(&["deploy"]).is_some(),
        public,
        after,
        workers,
        latency_ms,
        backlog: match role {
            Role::Proxy => 4096,
            _ => 511,
        },
        max_connections: max,
        edges: vec![],
        image,
    }
}

fn client_settings(s: &mut Service, env: &[Env], roles: &[Role], names: &[String]) {
    let about = |key: &str, to: usize| {
        let name = names[to].to_ascii_uppercase().replace(['-', '.'], "_");
        let words: &[&str] = match roles[to] {
            Role::Database => &["DB", "DATABASE", "PG", "POSTGRES", "MYSQL", "MONGO", "SQL"],
            Role::Cache => &["REDIS", "CACHE", "MEMCACHED"],
            Role::Queue => &["AMQP", "RABBITMQ", "KAFKA", "NATS", "QUEUE"],
            _ => &["HTTP", "API", "REQUEST", "UPSTREAM"],
        };
        let named = |w: &str| key.split('_').any(|part| part == w);
        // A setting that names the service is more exact than one that names its type.
        if key.contains(&name) {
            2
        } else {
            i32::from(words.iter().any(|w| named(w)))
        }
    };
    let general = |key: &str| (0..roles.len()).all(|t| about(key, t) == 0);
    for i in 0..s.edges.len() {
        let to = s.edges[i].to;
        let best = |want: &dyn Fn(&str) -> bool| {
            env.iter()
                .filter(|e| want(&e.key))
                .map(|e| {
                    (
                        if general(&e.key) {
                            1
                        } else {
                            about(&e.key, to) * 2
                        },
                        e,
                    )
                })
                .filter(|(score, _)| *score > 0)
                .max_by_key(|(score, _)| *score)
                .map(|(_, e)| e)
        };
        let timeout =
            best(&|k| k.contains("TIMEOUT") && !k.contains("IDLE") && !k.contains("KEEPALIVE"));
        if let Some((ms, e)) = timeout.and_then(|e| Some((duration_ms(&e.value, &e.key)?, e))) {
            if ms > 0.0 {
                s.edges[i].timeout_ms = Some(Set {
                    value: ms,
                    place: Some(e.place.clone()),
                });
            }
        }
        let tries =
            best(&|k| k.contains("RETRIES") || k.contains("RETRY_COUNT") || k.contains("ATTEMPTS"));
        if let Some((n, e)) = tries.and_then(|e| Some((e.value.trim().parse::<u32>().ok()?, e))) {
            let first = u32::from(e.key.contains("ATTEMPTS"));
            s.edges[i].retries = Set {
                value: n.saturating_sub(first).min(100),
                place: Some(e.place.clone()),
            };
        }
        if roles[to] != Role::Database {
            continue;
        }
        let pool = best(&|k| k.contains("POOL") && !k.contains("MIN") && !k.contains("TIMEOUT"));
        if let Some((n, e)) = pool.and_then(|e| Some((e.value.trim().parse::<u32>().ok()?, e))) {
            s.edges[i].pool = Some(Set {
                value: n.clamp(1, 10_000),
                place: Some(e.place.clone()),
            });
        }
        // Some libraries take the pool size in the address itself.
        for e in env {
            for key in [
                "connection_limit=",
                "pool_size=",
                "max_pool_size=",
                "maxPoolSize=",
            ] {
                let Some(at) = e.value.find(key) else {
                    continue;
                };
                let raw: String = e.value[at + key.len()..]
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect();
                if let Ok(value) = raw.parse::<u32>() {
                    let place = Place {
                        key: key.into(),
                        raw,
                        ..e.place.clone()
                    };
                    s.edges[i].pool = Some(Set {
                        value: value.clamp(1, 10_000),
                        place: Some(place),
                    });
                }
            }
        }
    }
}

type Found = (usize, Vec<Directive>);

fn proxies(
    raw: &mut [(Service, Vec<Env>)],
    configs: &[Found],
    find: &dyn Fn(&str) -> Option<usize>,
    replicas: &[u32],
    notes: &mut Vec<String>,
) {
    if configs.is_empty() {
        return;
    }
    let Some(at) = raw
        .iter()
        .position(|r| r.0.image.contains("nginx") || r.0.image.contains("openresty"))
        .or_else(|| raw.iter().position(|r| r.0.role == Role::Proxy))
    else {
        notes.push("The nginx file was not used, because no service runs nginx.".into());
        return;
    };
    raw[at].0.role = Role::Proxy;

    fn each<'a>(list: &'a [Directive], name: &str, out: &mut Vec<&'a Directive>) {
        for d in list {
            if d.name == name {
                out.push(d);
            }
            each(&d.block, name, out);
        }
    }

    // Upstream blocks may be in another file than the one that uses them.
    let mut upstreams: Vec<(&str, Vec<usize>)> = vec![];
    for (_, top) in configs {
        let mut found = vec![];
        each(top, "upstream", &mut found);
        for u in found {
            let name = u.args.first().map_or("", |s| s);
            let servers = u.block.iter().filter(|d| {
                d.name == "server" && !d.args.iter().any(|a| a == "down" || a == "backup")
            });
            let to = servers
                .filter_map(|d| d.args.first())
                .flat_map(|a| hosts(a))
                .filter_map(find)
                .collect();
            upstreams.push((name, to));
        }
    }

    #[derive(Clone, Default)]
    struct Inherited {
        read: Option<Set<f64>>,
        tries: Option<Set<u32>>,
        off: bool,
    }
    struct Walk<'a> {
        file: usize,
        upstreams: &'a [(&'a str, Vec<usize>)],
        find: &'a dyn Fn(&str) -> Option<usize>,
        replicas: &'a [u32],
        me: usize,
        edges: Vec<Edge>,
        groups: usize,
    }
    impl Walk<'_> {
        fn go(&mut self, list: &[Directive], mut have: Inherited) {
            for d in list {
                let raw = d.args.first().cloned().unwrap_or_default();
                let place = Some(Place {
                    file: self.file,
                    line: d.line,
                    key: d.name.clone(),
                    raw: raw.clone(),
                });
                match d.name.as_str() {
                    "proxy_read_timeout" => {
                        if let Some(value) = duration_ms(&raw, "SEC") {
                            have.read = Some(Set { value, place });
                        }
                    }
                    "proxy_next_upstream_tries" => {
                        if let Ok(value) = raw.parse() {
                            have.tries = Some(Set { value, place });
                        }
                    }
                    "proxy_next_upstream" => have.off = raw == "off",
                    _ => {}
                }
            }
            for d in list {
                if d.name == "proxy_pass" {
                    self.pass(d, &have);
                }
                self.go(&d.block, have.clone());
            }
        }

        fn pass(&mut self, d: &Directive, have: &Inherited) {
            let target = d.args.first().map_or("", |s| s);
            let mut to: Vec<usize> = vec![];
            for h in hosts(target) {
                match self.upstreams.iter().find(|u| u.0 == h) {
                    Some(u) => to.extend(&u.1),
                    None => to.extend((self.find)(h)),
                }
            }
            to.retain(|t| *t != self.me);
            to.dedup();
            if to.is_empty() {
                return;
            }
            let mut same: Vec<usize> = self.edges.iter().map(|e| e.to).collect();
            same.retain(|t| to.contains(t));
            if same.len() == to.len() {
                return;
            }
            // nginx tries the next server when one fails, and never the same one twice.
            let servers: u32 = to.iter().map(|t| self.replicas[*t]).sum();
            let limit = have.tries.as_ref().map_or(0, |t| t.value);
            let tries = match (have.off, limit) {
                (true, _) => 1,
                (false, 0) => servers,
                (false, n) => servers.min(n),
            };
            self.groups += 1;
            for t in to {
                self.edges.push(Edge {
                    to: t,
                    timeout_ms: Some(have.read.clone().unwrap_or(Set::default(60_000.0))),
                    retries: Set {
                        value: tries.saturating_sub(1).min(100),
                        place: have.tries.as_ref().and_then(|t| t.place.clone()),
                    },
                    pool: None,
                    group: self.groups,
                    line: Place {
                        file: self.file,
                        line: d.line,
                        key: "proxy_pass".into(),
                        raw: String::new(),
                    },
                });
            }
        }
    }
    let mut edges = vec![];
    let mut groups = 0;
    for (file, top) in configs {
        let mut w = Walk {
            file: *file,
            upstreams: &upstreams,
            find,
            replicas,
            me: at,
            edges: std::mem::take(&mut edges),
            groups,
        };
        w.go(top, Inherited::default());
        (edges, groups) = (w.edges, w.groups);

        let mut found = vec![];
        each(top, "worker_connections", &mut found);
        if let Some(n) = found
            .first()
            .and_then(|d| d.args.first())
            .and_then(|a| a.parse::<u32>().ok())
        {
            // Each visitor uses one connection to nginx and one from it.
            raw[at].0.workers.value = (n / 2).clamp(1, 100_000);
        }
    }
    if edges.is_empty() {
        notes.push("The nginx file does not send visitors to any service here.".into());
    } else {
        raw[at].0.edges = edges;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn files(compose: &str, nginx: &str) -> Vec<File> {
        vec![
            File {
                name: "compose.yml".into(),
                text: compose.into(),
            },
            File {
                name: "nginx.conf".into(),
                text: nginx.into(),
            },
        ]
    }

    #[test]
    fn reads_durations() {
        for (v, k, ms) in [
            ("5s", "", 5000.0),
            ("500ms", "", 500.0),
            ("1m30s", "", 90_000.0),
            ("30", "DB_TIMEOUT", 30_000.0),
            ("3000", "DB_TIMEOUT", 3000.0),
            ("30", "TIMEOUT_MS", 30.0),
        ] {
            assert_eq!(duration_ms(v, k), Some(ms), "{v} {k}");
        }
        assert_eq!(duration_ms("soon", ""), None);
    }

    #[test]
    fn finds_hosts() {
        assert_eq!(hosts("postgres://u:p@db:5432/x?a=b"), ["db"]);
        assert_eq!(hosts("k1:9092,k2:9092"), ["k1", "k2"]);
    }

    #[test]
    fn expands_defaults() {
        assert_eq!(expand("a${X:-b}c${Y}d"), "abcd");
    }

    #[test]
    fn connects_services() {
        let s = read(&files(
            "services:
  web:
    image: nginx:1.27
    ports: ['80:80']
  api:
    build: .
    deploy: { replicas: 3 }
    environment:
      DATABASE_URL: postgres://u:p@db/app?connection_limit=40
      DB_TIMEOUT: 30s
      REDIS_HOST: cache
      HTTP_RETRIES: 3
  cache: { image: redis:7 }
  db:
    image: postgres:16
    command: postgres -c max_connections=80
",
            "upstream back { server api:3000; }\nserver { proxy_read_timeout 10s; location / { proxy_pass http://back; } }",
        ))
        .unwrap();
        let [web, api, _, db] = &s.services[..] else {
            panic!()
        };
        assert_eq!(s.entry, [0]);
        assert_eq!(web.edges[0].timeout_ms.as_ref().unwrap().value, 10_000.0);
        // One server name with three copies gives nginx two more to try.
        assert_eq!(web.edges[0].retries.value, 2);
        assert_eq!((api.edges[0].to, api.edges[1].to), (2, 3));
        assert_eq!(api.edges[0].retries.value, 0);
        assert_eq!(api.edges[1].pool.as_ref().unwrap().value, 40);
        assert_eq!(api.edges[1].timeout_ms.as_ref().unwrap().value, 30_000.0);
        assert_eq!(db.max_connections.as_ref().unwrap().value, 80);
    }
}
