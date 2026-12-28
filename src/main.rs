//! The command line version. It uses the same engine as the website.

use ae_blackout::check::{self, Edit, Level};
use ae_blackout::model::{self, File};
use ae_blackout::sim::{self, Fault, Run, Verdict};
use ae_blackout::{all_edits, describe, json, prove, scenarios, DEFAULT_RPS, MAX_RPS};
use std::fmt::Write as _;
use std::io::{self, IsTerminal, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const LOGO: &str = r"
          ______  ____________
         / /\   \ \____________\
        / /  \   \  _________
       / / /\ \   \ \_________\
      / / /__\ \   \  ____________
     /_/ /____\ \___\ \____________\
";

const USAGE: &str = "AE Blackout shows how your servers fail before you deploy.

  ae-blackout                      check the Compose file in this folder
  ae-blackout path/to/project      check another folder
  ae-blackout compose.yml web.conf check these files

  --rps 200    visitors per second on a normal day (up to 2000)
  --fix        write the proposed changes to the files
  --json       print the result as JSON
  --no-color   print without colours
  --version    print the version

Exit code 0 means every fault is survived, 1 means a fault leaves the system
down or a line is a risk, and 2 means the files could not be read.
Nothing is started, and nothing leaves your computer.
";

struct Paint(bool);

impl Paint {
    fn with(&self, code: &str, s: &str) -> String {
        if self.0 {
            format!("\x1b[{code}m{s}\x1b[0m")
        } else {
            s.to_string()
        }
    }
}

/// Names come from the files, so they must not be able to control the terminal.
fn clean(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

/// Older Windows consoles print colour codes as text until this is switched on.
#[cfg(windows)]
fn enable_colour() -> bool {
    use std::os::windows::io::AsRawHandle;
    extern "system" {
        fn GetConsoleMode(handle: *mut std::ffi::c_void, mode: *mut u32) -> i32;
        fn SetConsoleMode(handle: *mut std::ffi::c_void, mode: u32) -> i32;
    }
    let handle = io::stdout().as_raw_handle().cast();
    let mut mode = 0;
    // SAFETY: the handle belongs to this process and `mode` outlives both calls.
    unsafe { GetConsoleMode(handle, &mut mode) != 0 && SetConsoleMode(handle, mode | 4) != 0 }
}

#[cfg(not(windows))]
fn enable_colour() -> bool {
    true
}

/// The Compose file of a folder and the nginx files it mounts.
fn discover(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let names = [
        "compose.yaml",
        "compose.yml",
        "docker-compose.yaml",
        "docker-compose.yml",
    ];
    let compose = names
        .iter()
        .map(|n| dir.join(n))
        .find(|p| p.is_file())
        .ok_or_else(|| format!("{} has no Docker Compose file.", dir.display()))?;
    let mut out = vec![compose.clone()];
    let text =
        std::fs::read_to_string(&compose).map_err(|e| format!("{}: {e}", compose.display()))?;
    if let Ok(root) = ae_blackout::yaml::parse(&text) {
        let services = root.get(&["services"]).map_or(&[][..], |s| s.entries());
        for (_, s) in services {
            for v in s.get(&["volumes"]).map_or(&[][..], |v| v.list()) {
                let Some((from, to)) = v.text().and_then(|t| t.split_once(':')) else {
                    continue;
                };
                if !to.contains("nginx") || !from.starts_with('.') {
                    continue;
                }
                let path = dir.join(from);
                if path.is_dir() {
                    let mut inside: Vec<PathBuf> = std::fs::read_dir(&path)
                        .map(|d| d.flatten().map(|e| e.path()).collect())
                        .unwrap_or_default();
                    inside.retain(|p| p.extension().is_some_and(|e| e == "conf"));
                    inside.sort();
                    out.extend(inside);
                } else if path.extension().is_some_and(|e| e == "conf") {
                    out.push(path);
                }
            }
        }
    }
    let usual = dir.join("nginx.conf");
    if out.len() == 1 && usual.is_file() {
        out.push(usual);
    }
    out.dedup();
    Ok(out)
}

fn run() -> Result<ExitCode, String> {
    let mut paths: Vec<PathBuf> = vec![];
    let mut rps = DEFAULT_RPS;
    let (mut as_json, mut plain, mut fix) = (false, false, false);
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_string_lossy().as_ref() {
            "--json" => as_json = true,
            "--no-color" => plain = true,
            "--fix" => fix = true,
            "--rps" => {
                rps = args
                    .next()
                    .and_then(|a| a.to_str()?.parse().ok())
                    .filter(|n| (1..=MAX_RPS).contains(n))
                    .ok_or(format!("--rps needs a number from 1 to {MAX_RPS}."))?;
            }
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(ExitCode::SUCCESS);
            }
            "--version" => {
                println!("AE Blackout {}", env!("CARGO_PKG_VERSION"));
                return Ok(ExitCode::SUCCESS);
            }
            t if t.starts_with('-') => return Err(format!("Unknown option {t}. Try --help.")),
            _ => paths.push(arg.into()),
        }
    }
    if paths.is_empty() {
        paths.push(".".into());
    }
    if let [dir] = &paths[..] {
        if dir.is_dir() {
            paths = discover(dir)?;
        }
    }
    let mut files = vec![];
    for p in &paths {
        let text = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
        files.push(File {
            name: p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            text,
        });
    }

    let system = model::read(&files)?;
    let findings = check::check(&system);
    let mut faults = vec![Fault::Nothing];
    faults.extend(scenarios(&system));
    let runs = in_parallel(&faults, |f| sim::run(&system, rps, *f));
    let bad: Vec<&Run> = runs
        .iter()
        .filter(|r| r.verdict() != Verdict::Holds)
        .collect();
    let proofs = in_parallel(&bad, |r| prove(&files, &findings, r, rps));
    let down = runs.iter().any(|r| r.verdict() == Verdict::StaysDown);
    let risk = findings.iter().any(|f| f.level == Level::Risk);

    let mut out = String::new();
    if as_json {
        let _ = writeln!(
            out,
            "{{\"rps\":{rps},\"system\":{},\"findings\":{},\"runs\":{}}}",
            json::system(&system, &files),
            json::findings(&findings, &files),
            json::list(&runs, |r| {
                let at = bad.iter().position(|b| b.fault == r.fault);
                let p = at.map_or("[]".into(), |i| json::proofs(&proofs[i]));
                format!("{{\"result\":{},\"helps\":{p}}}", json::summary(&system, r))
            })
        );
    } else {
        let colour = !plain
            && std::env::var_os("NO_COLOR").is_none()
            && io::stdout().is_terminal()
            && enable_colour();
        let p = Paint(colour);
        let _ = writeln!(out, "{}", p.with("38;5;69", LOGO));
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        let _ = writeln!(
            out,
            "  {}\n",
            p.with(
                "2",
                &clean(&format!(
                    "{} · {} services · {rps} visitors a second",
                    names.join(", "),
                    system.services.len()
                ))
            )
        );
        for n in &system.notes {
            let _ = writeln!(out, "  {}", p.with("33", &clean(n)));
        }
        let width = faults
            .iter()
            .map(|f| describe(&system, *f).chars().count())
            .max()
            .unwrap_or(0);
        for r in &runs {
            let (code, word) = match r.verdict() {
                Verdict::Holds => ("32", "HOLDS     "),
                Verdict::Recovers => ("33", "RECOVERS  "),
                Verdict::StaysDown => ("1;31", "STAYS DOWN"),
            };
            let what = clean(&describe(&system, r.fault));
            let served = (r.success() * 1000.0).floor() / 10.0;
            let _ = writeln!(
                out,
                "  {}  {what:width$}  {}",
                p.with(code, word),
                p.with("2", &format!("{served}% served"))
            );
            if let Some(i) = bad.iter().position(|b| b.fault == r.fault) {
                let served = |share: f64| (share * 1000.0).floor() / 10.0;
                if let Some((best, f)) = proofs[i]
                    .iter()
                    .find_map(|p| Some((p, &findings[p.finding?])))
                {
                    let to = match &f.edits[0] {
                        Edit::Replace(p, to) if p.key.is_empty() => to.clone(),
                        Edit::Replace(p, to) => format!("{} {to}", p.key.trim_end_matches('=')),
                        Edit::Insert(_, _, text) => {
                            text.split_whitespace().collect::<Vec<_>>().join(" ")
                        }
                    };
                    let better = format!(
                        "{}% and {} with \"{to}\" in {}:{}",
                        served(best.after),
                        best.verdict.name(),
                        files[f.place.file].name,
                        f.place.line,
                    );
                    let _ = writeln!(out, "              {}", p.with("36", &clean(&better)));
                }
                if let Some(all) = proofs[i].iter().find(|p| p.finding.is_none()) {
                    let text = format!(
                        "{}% and {} with all changes",
                        served(all.after),
                        all.verdict.name()
                    );
                    let _ = writeln!(out, "              {}", p.with("36", &text));
                }
            }
        }
        out.push('\n');
        for f in &findings {
            let (code, word) = match f.level {
                Level::Risk => ("1;31", "RISK"),
                Level::Warning => ("33", "WARN"),
                Level::Note => ("2", "NOTE"),
            };
            let place = format!("{}:{}", files[f.place.file].name, f.place.line);
            let _ = writeln!(out, "  {}  {}", p.with(code, word), clean(&f.title));
            let _ = writeln!(out, "        {}", p.with("2", &clean(&place)));
            if f.level != Level::Note {
                let _ = writeln!(out, "        {}", p.with("2", &clean(&f.why)));
            }
        }
        out.push('\n');
    }

    let edits = all_edits(&findings);
    if fix && !edits.is_empty() {
        for (path, (old, new)) in paths
            .iter()
            .zip(files.iter().zip(check::apply(&files, &edits)))
        {
            if old.text != new.text {
                std::fs::write(path, new.text).map_err(|e| format!("{}: {e}", path.display()))?;
                eprintln!("  Changed {}", path.display());
            }
        }
    } else if !as_json && !edits.is_empty() {
        let n = edits.len();
        let _ = writeln!(
            out,
            "  {n} changes can be made for you with --fix. Keep a copy or use Git first.\n"
        );
    }
    // A closed pipe, as in "| head", is not an error.
    let _ = io::stdout().write_all(out.as_bytes());
    Ok(ExitCode::from(u8::from(down || risk)))
}

fn in_parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::Mutex::new(vec![]);
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get().min(8));
    std::thread::scope(|s| {
        for _ in 0..workers.min(items.len()) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(item) = items.get(i) else { break };
                let r = f(item);
                done.lock().unwrap().push((i, r));
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort_by_key(|d| d.0);
    done.into_iter().map(|d| d.1).collect()
}

fn main() -> ExitCode {
    run().unwrap_or_else(|e| {
        eprintln!("  {}", clean(&e));
        ExitCode::from(2)
    })
}
