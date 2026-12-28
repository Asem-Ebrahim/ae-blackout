//! Writes results as JSON.

use crate::check::{Edit, Finding};
use crate::model::{File, System};
use crate::sim::Run;
use crate::{describe, Proof};
use std::fmt::{Display, Write};

pub fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out + "\""
}

pub fn list<T, S: Display>(items: impl IntoIterator<Item = T>, f: impl Fn(T) -> S) -> String {
    let mut out = String::from("[");
    for (i, item) in items.into_iter().enumerate() {
        let _ = write!(out, "{}{}", if i > 0 { "," } else { "" }, f(item));
    }
    out + "]"
}

fn percent(share: f64) -> String {
    // Rounded down, so that 100 only ever means every single one.
    format!("{}", (share * 1000.0).floor() / 10.0)
}

pub fn system(s: &System, files: &[File]) -> String {
    let services = list(&s.services, |v| {
        let edges = list(&v.edges, |e| {
            format!(
                "{{\"to\":{},\"timeout\":{},\"tries\":{},\"pool\":{}}}",
                e.to,
                e.timeout_ms
                    .as_ref()
                    .map_or("null".into(), |t| t.value.to_string()),
                e.retries.value + 1,
                e.pool
                    .as_ref()
                    .map_or("null".into(), |p| p.value.to_string()),
            )
        });
        format!(
            "{{\"name\":{},\"role\":\"{}\",\"image\":{},\"file\":{},\"line\":{},\"copies\":{},\"workers\":{},\"latency\":{},\"restart\":{},\"connections\":{},\"edges\":{edges}}}",
            quote(&v.name),
            v.role.name(),
            quote(&v.image),
            quote(&files[v.place.file].name),
            v.place.line,
            v.replicas.value,
            v.workers.value,
            v.latency_ms,
            v.restart,
            v.max_connections.as_ref().map_or("null".into(), |m| m.value.to_string()),
        )
    });
    format!(
        "{{\"services\":{services},\"entry\":{},\"notes\":{}}}",
        list(&s.entry, |e| e),
        list(&s.notes, |n| quote(n))
    )
}

pub fn findings(list_: &[Finding], files: &[File]) -> String {
    list(list_, |f| {
        let line = files[f.place.file]
            .text
            .lines()
            .nth(f.place.line.saturating_sub(1))
            .unwrap_or("");
        let changed = crate::check::apply(files, &f.edits);
        let edits = list(&f.edits, |e| match e {
            Edit::Replace(p, _) => {
                let at = |all: &[File]| {
                    let text = &all[p.file].text;
                    quote(text.lines().nth(p.line - 1).unwrap_or("").trim())
                };
                format!(
                    "{{\"line\":{},\"before\":{},\"after\":{}}}",
                    p.line,
                    at(files),
                    at(&changed)
                )
            }
            Edit::Insert(_, l, text) => format!(
                "{{\"line\":{},\"before\":null,\"after\":{}}}",
                l + 1,
                quote(text)
            ),
        });
        format!(
            "{{\"level\":\"{}\",\"title\":{},\"why\":{},\"file\":{},\"line\":{},\"text\":{},\"edits\":{edits}}}",
            f.level.name(),
            quote(&f.title),
            quote(&f.why),
            quote(&files[f.place.file].name),
            f.place.line,
            quote(line.trim()),
        )
    })
}

pub fn summary(s: &System, r: &Run) -> String {
    format!(
        "{{\"what\":{},\"verdict\":\"{}\",\"success\":{},\"requests\":{},\"wasted\":{}}}",
        quote(&describe(s, r.fault)),
        r.verdict().name(),
        percent(r.success()),
        r.requests,
        r.wasted
    )
}

pub fn timeline(s: &System, r: &Run) -> String {
    let services = list(&r.services, |v| {
        list(v, |x| {
            format!("[{},{},{},{}]", x.busy, x.waiting, x.failed, u8::from(x.up))
        })
    });
    format!(
        "{{\"summary\":{},\"ok\":{},\"failed\":{},\"p95\":{},\"services\":{services},\"edges\":{}}}",
        summary(s, r),
        list(&r.ok, |x| x),
        list(&r.failed, |x| x),
        list(&r.p95, |x| x),
        list(&r.edges, |e| list(e, |x| format!("[{},{}]", x.0, x.1))),
    )
}

pub fn proofs(p: &[Proof]) -> String {
    list(p, |p| {
        format!(
            "{{\"finding\":{},\"before\":{},\"after\":{},\"verdict\":\"{}\"}}",
            p.finding.map_or("null".into(), |f| f.to_string()),
            percent(p.before),
            percent(p.after),
            p.verdict.name()
        )
    })
}
