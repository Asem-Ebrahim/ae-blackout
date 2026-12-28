//! Reads server configuration, breaks things in a simulation, and proves which change helps.

pub mod check;
pub mod json;
pub mod model;
pub mod nginx;
pub mod sim;
pub mod yaml;

#[cfg(target_arch = "wasm32")]
mod wasm;

use check::{Edit, Finding};
use model::{File, Role, System};
use sim::{Fault, Run, Verdict};

pub const DEFAULT_RPS: u32 = 200;
pub const MAX_RPS: u32 = 2000;

/// Everything that is tried on a system: each service crashes, each gets slow, and visitors rush in.
pub fn scenarios(system: &System) -> Vec<Fault> {
    let mut reached = vec![false; system.services.len()];
    let mut order = system.entry.clone();
    let mut i = 0;
    while i < order.len() {
        let s = order[i];
        i += 1;
        if std::mem::replace(&mut reached[s], true) {
            continue;
        }
        order.extend(system.services[s].edges.iter().map(|e| e.to));
    }
    let mut seen = vec![];
    for s in order {
        if !seen.contains(&s) {
            seen.push(s);
        }
    }
    let mut out: Vec<Fault> = seen.iter().map(|s| Fault::Crash(*s)).collect();
    out.extend(
        seen.iter()
            .filter(|s| system.services[**s].role != Role::Proxy)
            .map(|s| Fault::Slow(*s)),
    );
    out.extend([2, 5, 10].map(Fault::Traffic));
    out
}

pub fn describe(system: &System, fault: Fault) -> String {
    let name = |s: usize| &system.services[s].name;
    match fault {
        Fault::Nothing => "A normal day".into(),
        Fault::Crash(s) => format!("{} crashes", name(s)),
        Fault::Slow(s) => format!("{} gets 20 times slower", name(s)),
        Fault::Traffic(n) => format!("{n} times the visitors"),
    }
}

pub struct Proof {
    /// Which finding was fixed. None means all of them together.
    pub finding: Option<usize>,
    pub before: f64,
    pub after: f64,
    pub verdict: Verdict,
}

/// Applies each proposed change to the real text and repeats the same fault.
/// Only changes that clearly help are returned, the best one first.
pub fn prove(files: &[File], findings: &[Finding], before: &Run, rps: u32) -> Vec<Proof> {
    let mut out: Vec<Proof> = vec![];
    let single = findings
        .iter()
        .enumerate()
        .map(|(i, f)| (Some(i), f.edits.clone()));
    for (finding, edits) in single.chain([(None, all_edits(findings))]) {
        if edits.is_empty() {
            continue;
        }
        let Ok(changed) = model::read(&check::apply(files, &edits)) else {
            continue;
        };
        let after = sim::run(&changed, rps, before.fault);
        let better = after.success() - before.success();
        if better >= 0.02 || (better > 0.0 && after.verdict() < before.verdict()) {
            out.push(Proof {
                finding,
                before: before.success(),
                after: after.success(),
                verdict: after.verdict(),
            });
        }
    }
    out.sort_by(|a, b| a.verdict.cmp(&b.verdict).then(b.after.total_cmp(&a.after)));
    out
}

/// All proposed changes together, without two changes to the same place.
pub fn all_edits(findings: &[Finding]) -> Vec<Edit> {
    let mut out: Vec<Edit> = vec![];
    for e in findings.iter().flat_map(|f| &f.edits) {
        let same = |o: &Edit| match (o, e) {
            (Edit::Replace(a, _), Edit::Replace(b, _)) => a == b,
            (a, b) => a == b,
        };
        if !out.iter().any(same) {
            out.push(e.clone());
        }
    }
    out
}
