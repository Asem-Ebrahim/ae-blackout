//! The browser calls these. Text goes in as parts separated by a zero byte, and JSON comes out.

use crate::model::{self, File};
use crate::sim::{self, Fault};
use crate::{all_edits, check, json, prove, scenarios};

#[no_mangle]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()).cast()
}

/// # Safety
/// `ptr` and `len` must come from `alloc` or from an answer, and may be freed once.
#[no_mangle]
pub unsafe extern "C" fn free(ptr: *mut u8, len: usize) {
    drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)));
}

/// Takes ownership of the input and answers with the address and length in one number.
///
/// # Safety
/// `ptr` and `len` must describe a buffer from `alloc` that was filled completely.
#[no_mangle]
pub unsafe extern "C" fn ask(ptr: *mut u8, len: usize) -> u64 {
    let bytes = Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len));
    let text = String::from_utf8_lossy(&bytes);
    let parts: Vec<&str> = text.split('\0').collect();
    let out = answer(&parts).unwrap_or_else(|e| format!("{{\"error\":{}}}", json::quote(&e)));
    let len = out.len() as u64;
    let out = Box::into_raw(out.into_bytes().into_boxed_slice());
    ((out.cast::<u8>() as usize as u64) << 32) | len
}

/// Parts are: the question, requests per second, a detail, then names and texts of files.
fn answer(parts: &[&str]) -> Result<String, String> {
    let [question, rps, detail, rest @ ..] = parts else {
        return Err("The question is incomplete.".into());
    };
    let files: Vec<File> = rest
        .chunks_exact(2)
        .map(|c| File {
            name: c[0].into(),
            text: c[1].into(),
        })
        .collect();
    let rps = rps
        .parse()
        .unwrap_or(crate::DEFAULT_RPS)
        .clamp(1, crate::MAX_RPS);
    let system = model::read(&files)?;
    let findings = check::check(&system);
    let faults = scenarios(&system);
    // Number 0 is a normal day, and the others follow the list of scenarios.
    let fault = |n: &str| -> Fault {
        let n: usize = n.parse().unwrap_or(0);
        n.checked_sub(1)
            .and_then(|n| faults.get(n))
            .copied()
            .unwrap_or(Fault::Nothing)
    };
    Ok(match *question {
        "read" => format!(
            "{{\"system\":{},\"findings\":{},\"scenarios\":{}}}",
            json::system(&system, &files),
            json::findings(&findings, &files),
            json::list(&faults, |f| {
                let (kind, n) = match f {
                    Fault::Crash(s) => ("crash", *s),
                    Fault::Slow(s) => ("slow", *s),
                    Fault::Traffic(n) => ("traffic", *n as usize),
                    Fault::Nothing => ("nothing", 0),
                };
                format!(
                    "{{\"kind\":\"{kind}\",\"n\":{n},\"what\":{}}}",
                    json::quote(&crate::describe(&system, *f))
                )
            })
        ),
        "run" => json::timeline(&system, &sim::run(&system, rps, fault(detail))),
        "summary" => json::summary(&system, &sim::run(&system, rps, fault(detail))),
        "prove" => {
            let before = sim::run(&system, rps, fault(detail));
            json::proofs(&prove(&files, &findings, &before, rps))
        }
        "fix" => {
            let edits = match detail.parse::<usize>() {
                Ok(n) => findings.get(n).map(|f| f.edits.clone()).unwrap_or_default(),
                Err(_) => all_edits(&findings),
            };
            json::list(&check::apply(&files, &edits), |f| json::quote(&f.text))
        }
        _ => return Err("The question is not known.".into()),
    })
}
