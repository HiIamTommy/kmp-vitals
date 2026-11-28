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

/// Kopie testovacího projektu s falešným gradlew, který jen vypíše argumenty.
#[cfg(unix)]
fn project_with_fake_gradle(name: &str, script_body: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy_dir(&fixture(name), dir.path());
    std::fs::write(
        dir.path().join("gradlew"),
        format!("#!/bin/sh\n{script_body}\n"),
    )
    .unwrap();
    dir
}

#[cfg(unix)]
fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            std::fs::create_dir_all(&target).unwrap();
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

#[cfg(unix)]
#[test]
fn test_command_runs_mapped_gradle_task() {
    let dir = project_with_fake_gradle(
        "compose-mp",
        "echo \"args: $*\"\necho '> Task :composeApp:testDebugUnitTest'\necho 'BUILD SUCCESSFUL in 1s'",
    );
    let (code, out, err) = vitals(&["-C", dir.path().to_str().unwrap(), "test", "--verbose"]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("args: :composeApp:testDebugUnitTest --console=plain"),
        "{out}"
    );
    assert!(err.contains("✓ Hotovo"), "{err}");
    assert!(dir.path().join(".vitals/history/builds.jsonl").is_file());
}

#[cfg(unix)]
#[test]
fn failed_build_shows_known_failure_hint() {
    let dir = project_with_fake_gradle(
        "compose-mp",
        "echo 'SDK location not found. Define a valid SDK location with an ANDROID_HOME environment variable' >&2\necho 'BUILD FAILED in 1s'\nexit 1",
    );
    let (code, _, err) = vitals(&["-C", dir.path().to_str().unwrap(), "build", "--no-check"]);
    assert_eq!(code, 1);
    assert!(err.contains("RUN-007"), "{err}");
    assert!(err.contains("✗ Build selhal"), "{err}");
}

#[cfg(not(target_os = "macos"))]
#[test]
fn run_ios_needs_macos() {
    let p = fixture("compose-mp");
    let (code, _, err) = vitals(&["-C", p.to_str().unwrap(), "run", "ios"]);
    assert_eq!(code, 2);
    assert!(err.contains("macOS"), "{err}");
}

#[test]
fn clean_lists_levels_without_deleting() {
    let p = fixture("compose-mp");
    let (code, out, _) = vitals(&["-C", p.to_str().unwrap(), "clean", "--json"]);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let levels: Vec<_> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["level"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(levels, ["project", "build-dirs", "konan", "gradle-cache"]);
}

#[test]
fn clean_build_dirs_needs_yes_when_not_interactive() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("settings.gradle.kts"),
        "include(\":app\")\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.path().join("app/build")).unwrap();
    std::fs::write(dir.path().join("app/build/out.bin"), vec![0u8; 10]).unwrap();
    let root = dir.path().to_str().unwrap();

    let (code, _, err) = vitals(&["-C", root, "clean", "build-dirs"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("--yes"));
    assert!(dir.path().join("app/build").exists());

    let (code, out, err) = vitals(&["-C", root, "clean", "build-dirs", "--yes"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("Uvolněno"));
    assert!(!dir.path().join("app/build").exists());
}

#[test]
fn daemons_json() {
    let (code, out, err) = vitals(&["daemons", "--json"]);
    assert_eq!(code, 0, "{err}");
    assert!(serde_json::from_str::<serde_json::Value>(&out)
        .unwrap()
        .is_array());
}
