//! Simulates every single request, in order of time.
//!
//! All arithmetic is exact, so a browser and a terminal give the same result.

use crate::model::{Role, System};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

pub const LENGTH_S: u64 = 60;
pub const FAULT_AT_S: u64 = 15;
pub const FAULT_END_S: u64 = 35;
/// How long a crashed service needs to come back when something restarts it.
pub const RESTART_S: u64 = 5;
pub const STEP_MS: u64 = 250;
pub const STEPS: usize = (LENGTH_S * 1000 / STEP_MS) as usize;
/// Visitors leave after this long.
const PATIENCE: u64 = 10_000_000;
/// The share of requests that the cache can answer without the database.
const CACHE_HITS: u64 = 80;
const MAX_DEPTH: u8 = 8;
const MAX_CALLS: usize = 400_000;
const SLOWDOWN: f64 = 20.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fault {
    Nothing,
    Crash(usize),
    Slow(usize),
    Traffic(u32),
}

#[derive(Clone, Default)]
pub struct ServiceStep {
    /// Busy workers, from 0 to 100.
    pub busy: u32,
    pub waiting: u32,
    pub failed: u32,
    pub up: bool,
}

pub struct Run {
    pub fault: Fault,
    pub ok: Vec<u32>,
    pub failed: Vec<u32>,
    /// Milliseconds that 95 of 100 successful visitors waited at most.
    pub p95: Vec<u32>,
    pub services: Vec<Vec<ServiceStep>>,
    /// Requests sent and failed over each connection, in the order of the services.
    pub edges: Vec<Vec<(u32, u32)>>,
    /// Answers that nobody was waiting for any more.
    pub wasted: u32,
    pub requests: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Verdict {
    /// Visitors noticed almost nothing.
    Holds,
    /// Visitors saw errors, and everything recovered afterwards.
    Recovers,
    /// The cause was over, but the errors were not.
    StaysDown,
}

impl Verdict {
    pub fn name(self) -> &'static str {
        match self {
            Verdict::Holds => "holds",
            Verdict::Recovers => "recovers",
            Verdict::StaysDown => "stays down",
        }
    }
}

impl Run {
    fn share(&self, from_s: u64, to_s: u64) -> f64 {
        let steps = (from_s * 1000 / STEP_MS) as usize..(to_s * 1000 / STEP_MS) as usize;
        let ok: u32 = self.ok[steps.clone()].iter().sum();
        let failed: u32 = self.failed[steps].iter().sum();
        // Silence means that everybody is still waiting.
        if ok + failed == 0 {
            0.0
        } else {
            f64::from(ok) / f64::from(ok + failed)
        }
    }

    pub fn success(&self) -> f64 {
        self.share(FAULT_AT_S, LENGTH_S)
    }

    pub fn verdict(&self) -> Verdict {
        if self.share(LENGTH_S - 10, LENGTH_S) < 0.95 {
            Verdict::StaysDown
        } else if self.share(5, LENGTH_S) >= 0.99 {
            Verdict::Holds
        } else {
            Verdict::Recovers
        }
    }
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32
    }

    /// A number between half and one and a half times the mean.
    fn around(&mut self, mean: u64) -> u64 {
        mean / 2 + mean * (self.next() & 0xffff) / 0x10000
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Event {
    Visitor,
    /// The own work of a call is finished.
    Worked {
        call: u32,
        gen: u32,
    },
    /// A caller stops waiting for its current attempt.
    TimedOut {
        call: u32,
        gen: u32,
        attempt: u32,
    },
    /// A visitor leaves.
    Left {
        call: u32,
        gen: u32,
    },
    Broken,
    Repaired,
    Sample,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Free,
    Queued,
    Working,
    Waiting,
}

#[derive(Clone)]
struct Call {
    gen: u32,
    state: State,
    service: usize,
    depth: u8,
    /// The caller, its generation and which attempt this is.
    parent: Option<(u32, u32, u32)>,
    born: u64,
    visitor_left: bool,
    /// Position in the list of connections.
    at: usize,
    /// Attempts made on this connection.
    tries: u32,
    /// Counts all attempts, so that late answers are recognised.
    attempt: u32,
    /// The connection in use and whether it holds a pool slot.
    using: Option<(usize, bool)>,
    skip_database: bool,
    picks: u64,
}

struct Live {
    up: bool,
    slow: bool,
    busy: u32,
    capacity: u32,
    queue: VecDeque<(u32, u32)>,
    queue_limit: usize,
    failed: u32,
}

struct Pool {
    used: u32,
    limit: u32,
    line: VecDeque<(u32, u32, u32)>,
    sent: u32,
    failed: u32,
}

struct Sim<'a> {
    system: &'a System,
    now: u64,
    order: u64,
    events: BinaryHeap<Reverse<(u64, u64, Event)>>,
    calls: Vec<Call>,
    free: Vec<u32>,
    live: Vec<Live>,
    pools: Vec<Vec<Pool>>,
    random: Random,
    ok: u32,
    bad: u32,
    times: Vec<u32>,
    run: Run,
}

pub fn run(system: &System, rps: u32, fault: Fault) -> Run {
    let live = system
        .services
        .iter()
        .map(|s| {
            let copies = s.replicas.value;
            let mut capacity = s.workers.value.saturating_mul(copies);
            let mut queue = (s.backlog as usize) * copies as usize;
            if let Some(max) = &s.max_connections {
                let max = max.value * copies;
                capacity = capacity.min(max);
                queue = (max - capacity) as usize;
            }
            Live {
                up: true,
                slow: false,
                busy: 0,
                capacity: capacity.max(1),
                queue: VecDeque::new(),
                queue_limit: queue,
                failed: 0,
            }
        })
        .collect();
    let pools = system
        .services
        .iter()
        .map(|s| {
            let pool = |e: &crate::model::Edge| Pool {
                used: 0,
                limit: e
                    .pool
                    .as_ref()
                    .map_or(u32::MAX, |p| p.value.saturating_mul(s.replicas.value)),
                line: VecDeque::new(),
                sent: 0,
                failed: 0,
            };
            s.edges.iter().map(pool).collect()
        })
        .collect();
    let mut sim = Sim {
        system,
        now: 0,
        order: 0,
        events: BinaryHeap::new(),
        calls: vec![],
        free: vec![],
        live,
        pools,
        random: Random(0x9E37_79B9_7F4A_7C15),
        ok: 0,
        bad: 0,
        times: vec![],
        run: Run {
            fault,
            ok: vec![],
            failed: vec![],
            p95: vec![],
            services: vec![vec![]; system.services.len()],
            edges: vec![vec![]; system.services.iter().map(|s| s.edges.len()).sum()],
            wasted: 0,
            requests: 0,
        },
    };
    sim.go(u64::from(rps.max(1)), fault);
    sim.run
}

impl Sim<'_> {
    fn later(&mut self, delay: u64, e: Event) {
        self.order += 1;
        self.events.push(Reverse((self.now + delay, self.order, e)));
    }

    fn go(&mut self, rps: u64, fault: Fault) {
        self.later(0, Event::Visitor);
        self.later(STEP_MS * 1000, Event::Sample);
        self.later(FAULT_AT_S * 1_000_000, Event::Broken);
        let restarts = match fault {
            Fault::Crash(s) => self.system.services[s]
                .restart
                .then_some(FAULT_AT_S + RESTART_S),
            _ => Some(FAULT_END_S),
        };
        if let Some(s) = restarts {
            self.later(s * 1_000_000, Event::Repaired);
        }
        while let Some(Reverse((time, _, event))) = self.events.pop() {
            self.now = time;
            match event {
                Event::Visitor => {
                    let second = time / 1_000_000;
                    let times = match fault {
                        Fault::Traffic(n) if (FAULT_AT_S..FAULT_END_S).contains(&second) => n,
                        _ => 1,
                    };
                    let gap = self
                        .random
                        .around(1_000_000 / (rps * u64::from(times)).max(1));
                    self.later(gap.max(1), Event::Visitor);
                    let n = self.system.entry.len() as u64;
                    let to = self.system.entry[(self.random.next() % n) as usize];
                    self.run.requests += 1;
                    if let Some((call, gen)) = self.call(to, None, 0) {
                        self.later(PATIENCE, Event::Left { call, gen });
                    }
                }
                Event::Worked { call, gen } => {
                    if self.alive(call, gen) && self.calls[call as usize].state == State::Working {
                        self.next(call);
                    }
                }
                Event::TimedOut { call, gen, attempt } => {
                    if self.alive(call, gen) && self.calls[call as usize].attempt == attempt {
                        self.answered(call, false);
                    }
                }
                Event::Left { call, gen } => {
                    if self.alive(call, gen) {
                        self.calls[call as usize].visitor_left = true;
                        self.bad += 1;
                    }
                }
                Event::Broken => match fault {
                    Fault::Crash(s) => self.crash(s),
                    Fault::Slow(s) => self.live[s].slow = true,
                    _ => {}
                },
                Event::Repaired => {
                    if let Fault::Crash(s) | Fault::Slow(s) = fault {
                        self.live[s].up = true;
                        self.live[s].slow = false;
                    }
                }
                Event::Sample => {
                    self.sample();
                    if self.run.ok.len() == STEPS {
                        return;
                    }
                    self.later(STEP_MS * 1000, Event::Sample);
                }
            }
        }
    }

    fn alive(&self, call: u32, gen: u32) -> bool {
        self.calls[call as usize].gen == gen
    }

    fn sample(&mut self) {
        self.run.ok.push(std::mem::take(&mut self.ok));
        self.run.failed.push(std::mem::take(&mut self.bad));
        self.times.sort_unstable();
        let p95 = self.times.get(self.times.len() * 95 / 100).copied();
        self.run.p95.push(p95.unwrap_or(0));
        self.times.clear();
        for (l, out) in self.live.iter_mut().zip(&mut self.run.services) {
            out.push(ServiceStep {
                busy: (u64::from(l.busy) * 100 / u64::from(l.capacity)) as u32,
                waiting: l.queue.len() as u32,
                failed: std::mem::take(&mut l.failed),
                up: l.up,
            });
        }
        for (p, out) in self.pools.iter_mut().flatten().zip(&mut self.run.edges) {
            out.push((std::mem::take(&mut p.sent), std::mem::take(&mut p.failed)));
        }
    }

    /// Hands a request to a service. None means it was refused at once.
    fn call(
        &mut self,
        to: usize,
        parent: Option<(u32, u32, u32)>,
        depth: u8,
    ) -> Option<(u32, u32)> {
        let l = &self.live[to];
        let full = l.busy >= l.capacity && l.queue.len() >= l.queue_limit;
        if !l.up || full || self.calls.len() - self.free.len() >= MAX_CALLS {
            self.live[to].failed += 1;
            if parent.is_none() {
                self.bad += 1;
            }
            return None;
        }
        let new = Call {
            gen: 0,
            state: State::Queued,
            service: to,
            depth,
            parent,
            born: self.now,
            visitor_left: false,
            at: 0,
            tries: 0,
            attempt: 0,
            using: None,
            skip_database: false,
            picks: self.random.next(),
        };
        let id = match self.free.pop() {
            Some(id) => {
                let gen = self.calls[id as usize].gen;
                self.calls[id as usize] = Call { gen, ..new };
                id
            }
            None => {
                self.calls.push(new);
                self.calls.len() as u32 - 1
            }
        };
        let gen = self.calls[id as usize].gen;
        let l = &mut self.live[to];
        if l.busy < l.capacity {
            self.start(id);
        } else {
            l.queue.push_back((id, gen));
        }
        Some((id, gen))
    }

    fn start(&mut self, id: u32) {
        let c = &mut self.calls[id as usize];
        c.state = State::Working;
        let gen = c.gen;
        let s = c.service;
        self.live[s].busy += 1;
        let slow = if self.live[s].slow { SLOWDOWN } else { 1.0 };
        let mean = (self.system.services[s].latency_ms * 1000.0 * slow) as u64;
        let time = self.random.around(mean.max(2));
        self.later(time, Event::Worked { call: id, gen });
    }

    /// Goes on to the next connection that this request needs, or finishes.
    fn next(&mut self, id: u32) {
        let c = &mut self.calls[id as usize];
        let s = &self.system.services[c.service];
        c.state = State::Waiting;
        c.tries = 0;
        if s.role == Role::Proxy {
            if c.at > 0 || s.edges.is_empty() || c.depth >= MAX_DEPTH {
                return self.finish(id, true);
            }
            return self.attempt(id);
        }
        let skips = |at: usize| {
            c.skip_database && self.system.services[s.edges[at].to].role == Role::Database
        };
        while c.at < s.edges.len() && skips(c.at) {
            c.at += 1;
        }
        if c.at >= s.edges.len() || c.depth >= MAX_DEPTH {
            return self.finish(id, true);
        }
        self.attempt(id);
    }

    fn attempt(&mut self, id: u32) {
        let c = &mut self.calls[id as usize];
        let s = &self.system.services[c.service];
        let edge = if s.role == Role::Proxy {
            // Every address gets the same share, and another try goes to another server.
            let groups = s.edges.last().map_or(0, |e| e.group) - s.edges[0].group + 1;
            let mut group: Vec<usize> = vec![];
            let mut pick = (c.picks % groups as u64) as usize + s.edges[0].group;
            while group.is_empty() {
                group = (0..s.edges.len())
                    .filter(|i| s.edges[*i].group == pick)
                    .collect();
                pick = if pick == s.edges[s.edges.len() - 1].group {
                    s.edges[0].group
                } else {
                    pick + 1
                };
            }
            group[((c.picks >> 8) as usize + c.tries as usize) % group.len()]
        } else {
            c.at
        };
        c.attempt += 1;
        c.using = Some((edge, false));
        let (gen, attempt, service) = (c.gen, c.attempt, c.service);
        if let Some(t) = &s.edges[edge].timeout_ms {
            let delay = ((t.value * 1000.0) as u64).max(1);
            // A limit past the end of the run never matters.
            if self.now + delay < LENGTH_S * 1_000_000 {
                self.later(
                    delay,
                    Event::TimedOut {
                        call: id,
                        gen,
                        attempt,
                    },
                );
            }
        }
        let p = &mut self.pools[service][edge];
        if p.used >= p.limit {
            p.line.push_back((id, gen, attempt));
        } else {
            self.send(id, edge);
        }
    }

    fn send(&mut self, id: u32, edge: usize) {
        let c = &mut self.calls[id as usize];
        c.using = Some((edge, true));
        let (parent, service, depth) = ((id, c.gen, c.attempt), c.service, c.depth);
        let p = &mut self.pools[service][edge];
        p.used += 1;
        p.sent += 1;
        let to = self.system.services[service].edges[edge].to;
        if self.call(to, Some(parent), depth + 1).is_none() {
            // A refusal takes a moment, so that endless retries still take time.
            let (call, gen, attempt) = parent;
            self.later(1000, Event::TimedOut { call, gen, attempt });
        }
    }

    /// Gives back the pool slot of a call, which may let another one start.
    fn release(&mut self, id: u32) {
        let c = &mut self.calls[id as usize];
        let service = c.service;
        let Some((edge, true)) = c.using.take() else {
            return;
        };
        self.pools[service][edge].used -= 1;
        while let Some((call, gen, attempt)) = self.pools[service][edge].line.pop_front() {
            if self.alive(call, gen) && self.calls[call as usize].attempt == attempt {
                return self.send(call, edge);
            }
        }
    }

    /// The current attempt of a call has ended.
    fn answered(&mut self, id: u32, ok: bool) {
        let c = &mut self.calls[id as usize];
        let service = c.service;
        // From here on, a late answer to the old attempt is not recognised.
        c.attempt += 1;
        let Some((edge, _)) = c.using else { return };
        self.release(id);
        let e = &self.system.services[service].edges[edge];
        let role = self.system.services[e.to].role;
        let c = &mut self.calls[id as usize];
        if !ok {
            self.pools[service][edge].failed += 1;
            c.tries += 1;
            if c.tries <= e.retries.value && !c.visitor_left {
                return self.attempt(id);
            }
            // Without the cache, the database has to answer everything.
            if role != Role::Cache {
                return self.finish(id, false);
            }
        } else if role == Role::Cache {
            c.skip_database = self.random.next() % 100 < CACHE_HITS;
        }
        c.at += 1;
        self.next(id);
    }

    fn finish(&mut self, id: u32, ok: bool) {
        let service = self.calls[id as usize].service;
        self.live[service].busy -= 1;
        if !ok {
            self.live[service].failed += 1;
        }
        self.end(id, ok);
        while let Some((next, gen)) = self.live[service].queue.pop_front() {
            if self.alive(next, gen) {
                return self.start(next);
            }
        }
    }

    /// Removes a call and tells whoever was waiting for it.
    fn end(&mut self, id: u32, ok: bool) {
        let c = &mut self.calls[id as usize];
        c.gen = c.gen.wrapping_add(1);
        c.state = State::Free;
        let (parent, born, left) = (c.parent, c.born, c.visitor_left);
        self.free.push(id);
        match parent {
            Some((p, gen, attempt)) => {
                if self.alive(p, gen) && self.calls[p as usize].attempt == attempt {
                    self.answered(p, ok);
                } else {
                    self.run.wasted += 1;
                }
            }
            None if left => self.run.wasted += 1,
            None if ok => {
                self.ok += 1;
                self.times.push(((self.now - born) / 1000) as u32);
            }
            None => self.bad += 1,
        }
    }

    fn crash(&mut self, s: usize) {
        self.live[s].up = false;
        self.live[s].queue.clear();
        self.live[s].busy = 0;
        for p in &mut self.pools[s] {
            p.used = 0;
            p.line.clear();
        }
        let here: Vec<(u32, u32)> = (0..self.calls.len())
            .filter(|i| self.calls[*i].service == s && self.calls[*i].state != State::Free)
            .map(|i| (i as u32, self.calls[i].gen))
            .collect();
        for (id, gen) in here {
            if self.alive(id, gen) {
                self.live[s].failed += 1;
                self.end(id, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{read, File};

    fn system(yaml: &str) -> System {
        read(&[File {
            name: "c.yml".into(),
            text: yaml.into(),
        }])
        .unwrap()
    }

    const BASIC: &str = "services:
  api: { image: x, ports: ['80:80'], restart: always, environment: { DB: 'pg://db', DB_TIMEOUT: 1s } }
  db: { image: 'postgres:16', restart: always }
";

    #[test]
    fn quiet_day_is_fine_and_repeatable() {
        let s = system(BASIC);
        let a = run(&s, 200, Fault::Nothing);
        assert_eq!(a.verdict(), Verdict::Holds);
        assert!(a.failed.iter().all(|f| *f == 0));
        let per_second = f64::from(a.requests) / LENGTH_S as f64;
        assert!((195.0..205.0).contains(&per_second), "{per_second}");
        let b = run(&s, 200, Fault::Nothing);
        assert_eq!((a.ok, a.p95), (b.ok, b.p95));
    }

    #[test]
    fn every_visitor_is_counted_once() {
        let s = system(BASIC);
        for fault in [
            Fault::Crash(1),
            Fault::Crash(0),
            Fault::Slow(1),
            Fault::Traffic(10),
        ] {
            let r = run(&s, 200, fault);
            let seen: u32 = r.ok.iter().sum::<u32>() + r.failed.iter().sum::<u32>();
            assert!(seen <= r.requests, "{fault:?}");
            // Only visitors of the last ten seconds may still be waiting.
            assert!(
                r.requests - seen <= 200 * 11,
                "{fault:?}: {seen} of {}",
                r.requests
            );
        }
    }

    #[test]
    fn a_crash_recovers_only_with_a_restart() {
        let s = system(BASIC);
        let r = run(&s, 200, Fault::Crash(1));
        assert_eq!(r.verdict(), Verdict::Recovers);
        let s = system(&BASIC.replace("'postgres:16', restart: always", "'postgres:16'"));
        assert_eq!(run(&s, 200, Fault::Crash(1)).verdict(), Verdict::StaysDown);
    }

    #[test]
    fn the_cache_protects_the_database() {
        let yaml = "services:
  api: { image: x, ports: ['80:80'], environment: { C: cache, D: db, CACHE_TIMEOUT: 100ms, DB_TIMEOUT: 1s, DB_POOL: 100 }, x-blackout: { workers: 2000 } }
  cache: { image: redis:7 }
  db: { image: postgres:16, x-blackout: { workers: 4 } }
";
        let s = system(yaml);
        // Four workers at 5 ms answer 800 a second, and the cache leaves only 400.
        assert_eq!(run(&s, 2000, Fault::Nothing).verdict(), Verdict::Holds);
        assert!(run(&s, 2000, Fault::Crash(1)).success() < 0.6);
    }

    #[test]
    fn loops_end() {
        let s = system("services:\n  a: { image: x, ports: ['1:1'], environment: { B: b } }\n  b: { image: x, environment: { A: a } }\n");
        let r = run(&s, 50, Fault::Nothing);
        assert!(r.requests > 0);
    }
}
