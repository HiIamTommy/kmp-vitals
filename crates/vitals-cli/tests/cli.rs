//! Testy binárky `vitals` nad testovacími projekty.

use std::path::PathBuf;
use std::process::Command;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn vitals(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_vitals"))
        .args(args)
        .env("NO_COLOR", "1")
        .output()
        .expect("vitals jde spustit");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn check_healthy_project_exits_zero() {
    let p = fixture("compose-mp");
    let (code, out, _) = vitals(&["-C", p.to_str().unwrap(), "check"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Skóre zdraví: 100/100"));
    assert!(out.contains("plně sdílené"));
}

#[test]
fn check_broken_project_fails_with_json() {
    let p = fixture("no-ui");
    let (code, out, _) = vitals(&["-C", p.to_str().unwrap(), "check", "--json"]);
    assert_eq!(code, 1);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(v["findings"].as_array().unwrap().len() > 5);
}

#[test]
fn check_area_filter_and_fail_on() {
    let p = fixture("no-ui");
    let (code, out, _) = vitals(&[
        "-C",
        p.to_str().unwrap(),
        "check",
        "--area",
        "deps",
        "--json",
    ]);
    assert_eq!(code, 1);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let areas = v["areas"].as_array().unwrap();
    assert_eq!(areas.len(), 1);
    assert_eq!(areas[0]["area"], "deps");
}

#[test]
fn not_a_gradle_project() {
    let dir = std::env::temp_dir();
    let (code, _, err) = vitals(&["-C", dir.to_str().unwrap(), "check"]);
    assert_eq!(code, 2);
    assert!(err.contains("settings.gradle"), "{err}");
}
