//! Runs the real program.

use std::path::{Path, PathBuf};
use std::process::Command;

fn shop() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/shop")
}

fn copy(name: &str) -> PathBuf {
    let to = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&to);
    std::fs::create_dir_all(&to).unwrap();
    for f in ["compose.yml", "nginx.conf"] {
        std::fs::copy(shop().join(f), to.join(f)).unwrap();
    }
    to
}

fn run(dir: &Path, args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_ae-blackout"))
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    let text = [out.stdout, out.stderr].concat();
    (out.status.code().unwrap(), String::from_utf8(text).unwrap())
}

#[test]
fn finds_the_nginx_file_and_reports_the_outage() {
    let (code, text) = run(&shop(), &["--no-color"]);
    assert_eq!(code, 1);
    assert!(text.contains("compose.yml, nginx.conf"), "{text}");
    assert!(text.contains("STAYS DOWN  db crashes"), "{text}");
}

#[test]
fn gives_the_same_numbers_as_the_browser() {
    // The same number is checked in web/tests/web.test.mjs.
    let (_, text) = run(&shop(), &["--json"]);
    assert!(
        text.contains("\"requests\":11993"),
        "{}",
        &text[text.len() - 600..]
    );
}

#[test]
fn fixing_makes_every_fault_survivable() {
    let dir = copy("fix");
    for _ in 0..3 {
        run(&dir, &["--fix"]);
    }
    let (code, text) = run(&dir, &["--no-color"]);
    assert_eq!(code, 0, "{text}");
    assert!(!text.contains("STAYS DOWN"));
    // Without --fix nothing is written.
    let before = std::fs::read_to_string(shop().join("compose.yml")).unwrap();
    let dir = copy("nofix");
    run(&dir, &[]);
    assert_eq!(
        std::fs::read_to_string(dir.join("compose.yml")).unwrap(),
        before
    );
}

#[test]
fn explains_mistakes() {
    let empty = Path::new(env!("CARGO_TARGET_TMPDIR")).join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    for args in [&[][..], &["--nope"], &["--rps", "0"], &["--rps"]] {
        assert_eq!(run(&empty, args).0, 2, "{args:?}");
    }
    let dir = copy("broken");
    std::fs::write(dir.join("compose.yml"), "services:\n  a: [\n").unwrap();
    let (code, text) = run(&dir, &[]);
    assert_eq!(code, 2);
    assert!(text.contains("line"), "{text}");
}
