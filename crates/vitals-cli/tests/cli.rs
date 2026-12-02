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

#[test]
fn check_android_only_project() {
    let p = fixture("android-only");
    let (code, out, _) = vitals(&["-C", p.to_str().unwrap(), "check"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Typ projektu: čistý Android"), "{out}");
    assert!(!out.contains("Sdílené UI"), "{out}");
    assert!(out.contains("Skóre zdraví: 100/100"), "{out}");
}

#[test]
fn check_ios_only_project() {
    let p = fixture("ios-only");
    let (code, out, _) = vitals(&["-C", p.to_str().unwrap(), "check"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Notes (iOS 16.0+, Swift 5.0, SPM)"), "{out}");
    assert!(out.contains("Typ projektu: čistý iOS"), "{out}");
    assert!(out.contains("ios       100"), "{out}");
    assert!(!out.contains("build     "), "{out}");
}

#[test]
fn ios_only_project_has_no_android() {
    let p = fixture("ios-only");
    let p = p.to_str().unwrap();
    let (code, _, err) = vitals(&["-C", p, "run", "android"]);
    assert_eq!(code, 2);
    assert!(err.contains("nemá Gradle"), "{err}");
    let (code, _, err) = vitals(&["-C", p, "clean", "konan"]);
    assert_eq!(code, 2);
    assert!(err.contains("nedává smysl"), "{err}");
    let (code, out, _) = vitals(&["-C", p, "clean", "--json"]);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let levels: Vec<_> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["level"].as_str().unwrap())
        .collect();
    assert_eq!(levels, ["project", "derived-data", "spm-cache", "all"]);
}

/// Bez macOS iOS příkazy jen vypíšou informační hlášku a skončí s kódem 1.
#[cfg(not(target_os = "macos"))]
#[test]
fn ios_commands_need_macos() {
    let p = fixture("ios-only");
    let p = p.to_str().unwrap();
    for args in [
        &["test"][..],
        &["build"],
        &["build", "--release"],
        &["run", "ios"],
        &["clean", "derived-data", "--yes"],
    ] {
        let mut all = vec!["-C", p];
        all.extend_from_slice(args);
        let (code, _, err) = vitals(&all);
        assert_eq!(code, 1, "{args:?}: {err}");
        assert!(err.contains("potřebuje macOS s Xcode"), "{args:?}: {err}");
        assert!(!err.contains("chyba:"), "{args:?}: {err}");
        assert!(!err.contains("xcodebuild"), "{args:?}: {err}");
    }
}

#[test]
fn run_ios_in_android_only_project() {
    let p = fixture("android-only");
    let (code, _, err) = vitals(&["-C", p.to_str().unwrap(), "run", "ios"]);
    assert_eq!(code, 2);
    assert!(err.contains("nemá iOS část"), "{err}");
}

#[cfg(unix)]
#[test]
fn test_command_in_android_only_project() {
    let dir = project_with_fake_gradle(
        "android-only",
        "echo \"args: $*\"\necho 'BUILD SUCCESSFUL in 1s'",
    );
    let (code, out, err) = vitals(&["-C", dir.path().to_str().unwrap(), "test", "--verbose"]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("args: :app:testDebugUnitTest :core:testDebugUnitTest --console=plain"),
        "{out}"
    );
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
    assert_eq!(code, 1);
    assert!(err.contains("potřebuje macOS s Xcode"), "{err}");
    let (code, _, err) = vitals(&["-C", p.to_str().unwrap(), "test", "ios"]);
    assert_eq!(code, 1);
    assert!(err.contains("potřebuje macOS s Xcode"), "{err}");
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
    // KMP s iosApp má i úrovně pro Xcode.
    assert_eq!(
        levels,
        [
            "project",
            "build-dirs",
            "konan",
            "gradle-cache",
            "derived-data",
            "spm-cache",
            "all"
        ]
    );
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

/// Projekt s Android aplikací a detektem a falešným gradlew, který zapíše reporty linterů.
#[cfg(unix)]
fn lint_project() -> tempfile::TempDir {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    fs::write(r.join("settings.gradle.kts"), "include(\":app\")\n").unwrap();
    fs::write(r.join("build.gradle.kts"), "").unwrap();
    fs::create_dir_all(r.join("app/src/main/kotlin")).unwrap();
    fs::write(
        r.join("app/build.gradle.kts"),
        "plugins {\n  id(\"com.android.application\")\n  id(\"io.gitlab.arturbosch.detekt\")\n}\n",
    )
    .unwrap();
    fs::create_dir_all(r.join("gradle/wrapper")).unwrap();
    fs::write(r.join("gradle/wrapper/gradle-wrapper.jar"), "").unwrap();
    fs::write(
        r.join("gradlew"),
        r#"#!/bin/sh
echo "args: $*"
mkdir -p app/build/reports/detekt
cat > app/build/reports/lint-results-debug.xml <<'X'
<issues><issue id="HardcodedText" severity="Error" message="Hardcoded string &quot;Hi&quot;"><location file="PROJ/app/src/main/res/layout/main.xml" line="7" column="9"/></issue></issues>
X
cat > app/build/reports/detekt/detekt.xml <<'X'
<checkstyle><file name="PROJ/app/src/main/kotlin/A.kt"><error line="3" column="1" severity="warning" message="Too long" source="detekt.LongMethod"/></file></checkstyle>
X
sed -i.bak "s#PROJ#$(pwd)#" app/build/reports/lint-results-debug.xml app/build/reports/detekt/detekt.xml
echo "> Task :app:lint FAILED"
echo "> Task :app:detekt"
echo "BUILD FAILED in 2s"
exit 1
"#,
    )
    .unwrap();
    dir
}

#[cfg(unix)]
#[test]
fn lint_android_reads_reports() {
    let dir = lint_project();
    let p = dir.path().to_str().unwrap();
    let (code, _, err) = vitals(&["-C", p, "lint", "android"]);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("app/src/main/res/layout/main.xml"), "{err}");
    assert!(err.contains("Hardcoded string \"Hi\""), "{err}");
    assert!(err.contains("[detekt LongMethod]"), "{err}");
    assert!(err.contains("✗ Lint našel chyby"), "{err}");
    // Selhání tasku lint vysvětlují nálezy, takže se neukazuje „Co se pokazilo“.
    assert!(!err.contains("Co se pokazilo"), "{err}");

    let (code, out, _) = vitals(&["-C", p, "lint", "--json"]);
    assert_eq!(code, 1);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["success"], false);
    assert_eq!(v["issues"].as_array().unwrap().len(), 2);
    assert_eq!(v["tools"][0]["tool"], "android-lint");
    assert_eq!(v["tools"][0]["errors"], 1);
}

#[cfg(unix)]
#[test]
fn lint_ios_runs_only_kotlin_linters_and_skips_swiftlint() {
    let dir = lint_project();
    std::fs::create_dir_all(dir.path().join("iosApp/iosApp")).unwrap();
    std::fs::write(dir.path().join("iosApp/iosApp/App.swift"), "").unwrap();
    let p = dir.path().to_str().unwrap();
    let (_, out, err) = vitals(&["-C", p, "lint", "ios", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let tools: Vec<_> = v["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["tool"].as_str().unwrap().to_string())
        .filter(|t| t != "swiftlint")
        .collect();
    assert_eq!(tools, ["detekt"], "{err}");
    assert!(err.contains("▶ gradlew detekt --continue"), "{err}");
    // Na CI s macOS může být SwiftLint nainstalovaný, pak běží místo přeskočení.
    let swiftlint_ran = v["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["tool"] == "swiftlint");
    if !swiftlint_ran {
        assert_eq!(v["skipped"][0]["tool"], "swiftlint");
    }
}

#[test]
fn run_list_shows_variants_and_commands() {
    let p = fixture("android-flavors");
    let (code, out, _) = vitals(&["-C", p.to_str().unwrap(), "run", "--list"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("* playDebug"), "{out}");
    assert!(
        out.contains("vitals run --variant huaweiStaging  com.example.flavors.huawei.staging"),
        "{out}"
    );

    let p = fixture("compose-mp");
    let (code, out, _) = vitals(&["-C", p.to_str().unwrap(), "run", "--list"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("vitals run android --release"), "{out}");
    assert!(out.contains("vitals run ios --scheme iosApp"), "{out}");
    assert!(
        out.contains("vitals run ios --configuration Release"),
        "{out}"
    );
}

#[test]
fn run_rejects_mixed_platform_options() {
    let p = fixture("compose-mp");
    let (code, _, err) = vitals(&[
        "-C",
        p.to_str().unwrap(),
        "run",
        "--variant",
        "debug",
        "--scheme",
        "iosApp",
    ]);
    assert_eq!(code, 2);
    assert!(err.contains("Vyber platformu"), "{err}");
}

#[cfg(unix)]
#[test]
fn bare_run_picks_target_and_default_variant() {
    let script = "echo \"args: $*\"\necho 'BUILD SUCCESSFUL in 1s'";
    // KMP s Androidem i iOS: Android a nápověda k iOS.
    let dir = project_with_fake_gradle("compose-mp", script);
    let (_, out, err) = vitals(&[
        "-C",
        dir.path().to_str().unwrap(),
        "run",
        "--no-check",
        "--verbose",
    ]);
    assert!(err.contains("spouštím Android"), "{err}");
    assert!(err.contains("`vitals run ios`"), "{err}");
    assert!(err.contains("vitals run android --release"), "{err}");
    assert!(out.contains("args: :composeApp:installDebug"), "{out}");

    // Flavors: výchozí flavor (isDefault) s debug build typem a výpis dalších variant.
    let dir = project_with_fake_gradle("android-flavors", script);
    let path = dir.path().to_str().unwrap();
    let (_, out, err) = vitals(&["-C", path, "run", "--no-check", "--verbose"]);
    assert!(out.contains("args: :app:installPlayDebug"), "{out}");
    assert!(err.contains("Varianta: playDebug"), "{err}");
    assert!(err.contains("vitals run --variant huaweiDebug"), "{err}");
    let (_, out, _) = vitals(&[
        "-C",
        path,
        "run",
        "--variant",
        "huaweistaging",
        "--no-check",
        "--verbose",
    ]);
    assert!(out.contains("args: :app:installHuaweiStaging"), "{out}");
    let (_, out, _) = vitals(&["-C", path, "run", "--release", "--no-check", "--verbose"]);
    assert!(out.contains("args: :app:installPlayRelease"), "{out}");

    // vitals.toml: výchozí platforma.
    let dir = project_with_fake_gradle("compose-mp", script);
    std::fs::write(
        dir.path().join("vitals.toml"),
        "[run]\ntarget = \"android\"\n",
    )
    .unwrap();
    let (_, _, err) = vitals(&["-C", dir.path().to_str().unwrap(), "run", "--no-check"]);
    assert!(err.contains("podle [run] target"), "{err}");
}

#[cfg(not(target_os = "macos"))]
#[test]
fn bare_run_in_ios_project_needs_macos() {
    let p = fixture("ios-only");
    let (code, _, err) = vitals(&["-C", p.to_str().unwrap(), "run"]);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("spouštím iOS"), "{err}");
    assert!(err.contains("potřebuje macOS s Xcode"), "{err}");
}

fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            std::fs::create_dir_all(&target).unwrap();
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// compose-mp s problémy, které `check --fix` umí opravit.
fn broken_compose_mp() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&fixture("compose-mp"), dir.path());
    let p = dir.path();
    std::fs::write(
        p.join("gradle.properties"),
        "org.gradle.jvmargs=-Xmx1g\r\nkotlin.native.cacheKind=none\r\nkotlin.mpp.stability.nowarn=true\r\n",
    )
    .unwrap();
    let catalog = p.join("gradle/libs.versions.toml");
    let text = std::fs::read_to_string(&catalog).unwrap().replace(
        "[plugins]",
        "ktor-old = { module = \"io.ktor:ktor-client-core\", version = \"2.3.0\" }\n\n[plugins]",
    );
    std::fs::write(&catalog, text).unwrap();
    let build = p.join("composeApp/build.gradle.kts");
    let text = std::fs::read_to_string(&build).unwrap().replace(
        "iosMain.dependencies {",
        "iosMain.dependencies {\n            implementation(libs.ktor.old)",
    );
    std::fs::write(&build, text).unwrap();
    dir
}

#[test]
fn check_fix_dry_run_writes_nothing() {
    let dir = broken_compose_mp();
    let props = dir.path().join("gradle.properties");
    let before = std::fs::read_to_string(&props).unwrap();
    let (code, out, _) = vitals(&[
        "-C",
        dir.path().to_str().unwrap(),
        "doctor",
        "--fix",
        "--dry-run",
    ]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("BUILD-011"), "{out}");
    assert!(out.contains("- org.gradle.jvmargs=-Xmx1g"), "{out}");
    assert!(out.contains("+ org.gradle.jvmargs=-Xmx4g"), "{out}");
    assert!(out.contains("Nic jsem nezapsal"), "{out}");
    assert_eq!(std::fs::read_to_string(&props).unwrap(), before);
}

#[test]
fn check_fix_without_terminal_needs_yes() {
    let dir = broken_compose_mp();
    let props = dir.path().join("gradle.properties");
    let before = std::fs::read_to_string(&props).unwrap();
    let (code, out, _) = vitals(&["-C", dir.path().to_str().unwrap(), "check", "--fix"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("--yes"), "{out}");
    assert_eq!(std::fs::read_to_string(&props).unwrap(), before);
}

#[test]
fn check_fix_yes_repairs_project() {
    let dir = broken_compose_mp();
    let p = dir.path();
    let (code, out, _) = vitals(&["-C", p.to_str().unwrap(), "check", "--fix", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("→ 100"), "{out}");
    let props = std::fs::read_to_string(p.join("gradle.properties")).unwrap();
    // Konce řádků z Windows zůstanou.
    assert_eq!(
        props,
        "org.gradle.jvmargs=-Xmx4g\r\norg.gradle.caching=true\r\norg.gradle.parallel=true\r\norg.gradle.configuration-cache=true\r\n"
    );
    let catalog = std::fs::read_to_string(p.join("gradle/libs.versions.toml")).unwrap();
    assert!(
        catalog.contains(
            "ktor-old = { module = \"io.ktor:ktor-client-core\", version.ref = \"ktor\" }"
        ),
        "{catalog}"
    );
    let (code, out, _) = vitals(&["-C", p.to_str().unwrap(), "check", "--fix", "--json"]);
    assert_eq!(code, 0, "{out}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["changes"].as_array().unwrap().len(), 0);
}

/// Malý HTTP server, který odpovídá maven-metadata.xml podle mapy cesta → verze.
fn fake_repo(files: Vec<(&'static str, &'static str)>) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            reader.read_line(&mut first).unwrap_or(0);
            loop {
                let mut l = String::new();
                if reader.read_line(&mut l).unwrap_or(0) == 0 || l == "\r\n" {
                    break;
                }
            }
            let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
            let body = files
                .iter()
                .find(|(p, _)| path.ends_with(p))
                .map(|(_, b)| *b);
            let mut s = stream;
            let resp = match body {
                Some(b) => format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                    b.len()
                ),
                None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_string(),
            };
            let _ = s.write_all(resp.as_bytes());
        }
    });
    format!("http://{addr}/")
}

fn vitals_env(args: &[&str], env: &[(&str, &str)]) -> (i32, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_vitals"));
    cmd.args(args).env("NO_COLOR", "1");
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn meta(versions: &[&str]) -> &'static str {
    let v: String = versions
        .iter()
        .map(|v| format!("<version>{v}</version>"))
        .collect();
    Box::leak(
        format!("<metadata><versioning><versions>{v}</versions></versioning></metadata>")
            .into_boxed_str(),
    )
}

#[test]
fn deps_reports_and_updates_from_repository() {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&fixture("compose-mp"), dir.path());
    let repo = fake_repo(vec![
        (
            "io/ktor/ktor-client-core/maven-metadata.xml",
            meta(&["3.0.3", "3.1.0", "4.0.0-beta1"]),
        ),
        (
            "io/ktor/ktor-client-okhttp/maven-metadata.xml",
            meta(&["3.0.3", "3.1.0"]),
        ),
        (
            "io/ktor/ktor-client-darwin/maven-metadata.xml",
            meta(&["3.0.3", "3.1.0"]),
        ),
        (
            "org.jetbrains.kotlin.multiplatform.gradle.plugin/maven-metadata.xml",
            meta(&["2.1.0", "2.1.20", "2.2.0-RC"]),
        ),
        (
            "org.jetbrains.kotlin.plugin.compose.gradle.plugin/maven-metadata.xml",
            meta(&["2.1.0", "2.1.20"]),
        ),
        ("gradle", "{\"version\": \"8.11.1\"}"),
    ]);
    let gradle_url = format!("{repo}gradle");
    let env = [
        ("VITALS_MAVEN_REPOS", repo.as_str()),
        ("VITALS_GRADLE_VERSIONS_URL", gradle_url.as_str()),
    ];
    let p = dir.path().to_str().unwrap();
    let (code, out, err) = vitals_env(&["-C", p, "deps", "--refresh"], &env);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("ktor"), "{out}");
    assert!(out.contains("3.1.0"), "{out}");
    assert!(out.contains("2.1.20"), "{out}");
    // Beta a RC se nenabízí.
    assert!(
        !out.contains("4.0.0-beta1") && !out.contains("2.2.0-RC"),
        "{out}"
    );

    let (code, out, _) = vitals_env(&["-C", p, "deps", "--json"], &env);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let ktor = v["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "ktor")
        .unwrap();
    assert_eq!(ktor["target"], "3.1.0");
    assert_eq!(ktor["bump"], "minor");

    let (code, out, _) = vitals_env(&["-C", p, "deps", "--update", "ktor", "--yes"], &env);
    assert_eq!(code, 0, "{out}");
    let catalog = std::fs::read_to_string(dir.path().join("gradle/libs.versions.toml")).unwrap();
    assert!(catalog.contains("ktor = \"3.1.0\""), "{catalog}");
    assert!(catalog.contains("kotlin = \"2.1.0\""), "{catalog}");
}

/// Falešné Android SDK s `adb`, který vrací připravený logcat.
#[cfg(unix)]
fn fake_adb_sdk() -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;
    let sdk = tempfile::tempdir().unwrap();
    let tools = sdk.path().join("platform-tools");
    std::fs::create_dir_all(&tools).unwrap();
    let crash = "--------- beginning of crash\n\
12-01 19:45:01.123  4321  4321 E AndroidRuntime: FATAL EXCEPTION: main\n\
12-01 19:45:01.123  4321  4321 E AndroidRuntime: Process: com.example.androidonly, PID: 4321\n\
12-01 19:45:01.123  4321  4321 E AndroidRuntime: java.lang.IllegalStateException: Boom\n\
12-01 19:45:01.123  4321  4321 E AndroidRuntime: \tat com.example.androidonly.MainActivity.onCreate(MainActivity.kt:12)\n\
12-01 19:45:01.123  4321  4321 E AndroidRuntime: \tat android.app.Activity.performCreate(Activity.java:8000)\n";
    let live = "12-01 19:45:00.000  1000  1000 I ActivityManager: Start proc 4321:com.example.androidonly/u0a1 for activity\n\
12-01 19:45:00.100  4321  4321 D MainActivity: ahoj z aplikace\n\
12-01 19:45:00.200  999  999 D OtherApp: cizí řádek\n\
12-01 19:45:00.300  4321  4321 W MainActivity: varování\n";
    let script = format!(
        "#!/bin/sh\n\
if [ \"$1\" = \"-s\" ]; then shift; shift; fi\n\
case \"$1 $2 $3\" in\n\
  \"get-state  \") echo device ;;\n\
  \"shell pidof -s\") echo 4321 ;;\n\
  \"logcat -d -b\") printf '%s' '{crash}' ;;\n\
  \"logcat -c \") ;;\n\
  \"logcat -v threadtime\") printf '%s' '{live}' ;;\n\
  *) echo \"neznámé: $*\" >&2; exit 1 ;;\n\
esac\n"
    );
    let adb = tools.join("adb");
    std::fs::write(&adb, script).unwrap();
    std::fs::set_permissions(&adb, std::fs::Permissions::from_mode(0o755)).unwrap();
    sdk
}

#[cfg(unix)]
#[test]
fn crash_android_shows_last_crash() {
    let sdk = fake_adb_sdk();
    let p = fixture("android-only");
    let (code, out, err) = vitals_env(
        &["-C", p.to_str().unwrap(), "crash"],
        &[("ANDROID_HOME", sdk.path().to_str().unwrap())],
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(
        out.contains("java.lang.IllegalStateException: Boom"),
        "{out}"
    );
    assert!(out.contains("MainActivity.kt:12"), "{out}");
}

#[cfg(unix)]
#[test]
fn logs_android_filters_by_app_pid() {
    let sdk = fake_adb_sdk();
    let p = fixture("android-only");
    let (code, out, err) = vitals_env(
        &["-C", p.to_str().unwrap(), "logs", "android", "--level", "d"],
        &[("ANDROID_HOME", sdk.path().to_str().unwrap())],
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("ahoj z aplikace"), "{out}");
    assert!(out.contains("varování"), "{out}");
    assert!(!out.contains("cizí řádek"), "{out}");
    let (_, out, _) = vitals_env(
        &["-C", p.to_str().unwrap(), "logs", "--level", "w"],
        &[("ANDROID_HOME", sdk.path().to_str().unwrap())],
    );
    assert!(
        !out.contains("ahoj z aplikace") && out.contains("varování"),
        "{out}"
    );
}

#[test]
fn logs_ios_needs_macos() {
    if cfg!(target_os = "macos") {
        return;
    }
    let p = fixture("ios-only");
    let (code, _, err) = vitals(&["-C", p.to_str().unwrap(), "crash", "ios"]);
    assert_eq!(code, 1);
    assert!(err.contains("macOS"), "{err}");
}

/// Falešný domovský adresář s cache Gradle, Kotlin/Native a Xcode.
fn fake_home() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    for (dir, bytes) in [
        (".gradle/caches/8.5", 1000usize),
        (".gradle/caches/8.11.1", 10),
        (".gradle/caches/modules-2/files-2.1", 500),
        (".gradle/wrapper/dists/gradle-8.5-bin", 2000),
        (".gradle/daemon/8.5", 100),
        (".konan/kotlin-native-prebuilt-linux-x86_64-2.0.0", 3000),
        (".konan/kotlin-native-prebuilt-linux-x86_64-2.1.0", 3000),
        (
            "Library/Developer/Xcode/DerivedData/Gone-abcdefghijklmnopqrstuvwxyz",
            700,
        ),
    ] {
        std::fs::create_dir_all(h.join(dir)).unwrap();
        std::fs::write(h.join(dir).join("data"), vec![0u8; bytes]).unwrap();
    }
    std::fs::write(
        h.join("Library/Developer/Xcode/DerivedData/Gone-abcdefghijklmnopqrstuvwxyz/info.plist"),
        "<plist><dict><key>WorkspacePath</key><string>/neexistuje/Gone.xcodeproj</string></dict></plist>",
    )
    .unwrap();
    home
}

fn home_env(home: &std::path::Path) -> Vec<(&'static str, String)> {
    vec![
        ("HOME", home.display().to_string()),
        ("USERPROFILE", home.display().to_string()),
        (
            "GRADLE_USER_HOME",
            home.join(".gradle").display().to_string(),
        ),
        ("KONAN_DATA_DIR", home.join(".konan").display().to_string()),
    ]
}

#[test]
fn cache_prune_keeps_project_versions() {
    let home = fake_home();
    let h = home.path();
    let env = home_env(h);
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let p = fixture("compose-mp");
    let (code, out, err) = vitals_env(&["cache"], &env);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("Kotlin/Native"), "{out}");
    let (code, out, err) = vitals_env(
        &[
            "-C",
            p.to_str().unwrap(),
            "cache",
            "prune",
            "--days",
            "0",
            "--yes",
        ],
        &env,
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("Uvolněno"), "{out}");
    // Staré verze pryč, verze projektu (Gradle 8.11.1, Kotlin 2.1.0) a závislosti zůstaly.
    assert!(!h.join(".gradle/caches/8.5").exists());
    assert!(!h.join(".gradle/wrapper/dists/gradle-8.5-bin").exists());
    assert!(!h
        .join(".konan/kotlin-native-prebuilt-linux-x86_64-2.0.0")
        .exists());
    assert!(!h
        .join("Library/Developer/Xcode/DerivedData/Gone-abcdefghijklmnopqrstuvwxyz")
        .exists());
    assert!(h.join(".gradle/caches/8.11.1").exists());
    assert!(h.join(".gradle/caches/modules-2").exists());
    assert!(h
        .join(".konan/kotlin-native-prebuilt-linux-x86_64-2.1.0")
        .exists());
}

#[test]
fn clean_all_removes_everything_for_project() {
    let home = fake_home();
    let h = home.path();
    let env = home_env(h);
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&fixture("compose-mp"), dir.path());
    std::fs::create_dir_all(dir.path().join("composeApp/build/x")).unwrap();
    std::fs::write(dir.path().join("composeApp/build/x/a"), vec![0u8; 100]).unwrap();
    let (code, out, err) = vitals_env(
        &["-C", dir.path().to_str().unwrap(), "clean", "all", "--yes"],
        &env,
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("Uvolněno"), "{out}");
    assert!(!dir.path().join("composeApp/build").exists());
    assert!(!h.join(".gradle/caches").exists());
    assert!(!h.join(".konan").exists());
    assert!(!h.join("Library/Developer/Xcode/DerivedData").exists());
    assert!(dir.path().join("settings.gradle.kts").exists());
}

/// Falešné SDK se dvěma připojenými Android zařízeními.
#[cfg(unix)]
fn fake_devices_sdk(devices: &str) -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;
    let sdk = tempfile::tempdir().unwrap();
    let tools = sdk.path().join("platform-tools");
    std::fs::create_dir_all(&tools).unwrap();
    let script = format!(
        "#!/bin/sh\n\
serial=''\n\
if [ \"$1\" = \"-s\" ]; then serial=$2; shift; shift; fi\n\
case \"$1 $2\" in\n\
  \"devices -l\") printf 'List of devices attached\\n{devices}\\n' ;;\n\
  \"emu avd\") echo Pixel_8_API_35; echo OK ;;\n\
  \"shell getprop\") echo 15 ;;\n\
  \"shell monkey\") echo \"launched on $serial $ANDROID_SERIAL\" ;;\n\
  *) exit 0 ;;\n\
esac\n"
    );
    let adb = tools.join("adb");
    std::fs::write(&adb, script).unwrap();
    std::fs::set_permissions(&adb, std::fs::Permissions::from_mode(0o755)).unwrap();
    sdk
}

#[cfg(unix)]
#[test]
fn devices_and_run_on_selected_device() {
    let two = "emulator-5554 device product:sdk model:sdk_gphone64 transport_id:1\\nR58M123 device product:a model:Galaxy_S23 transport_id:2";
    let sdk = fake_devices_sdk(two);
    let env = [("ANDROID_HOME", sdk.path().to_str().unwrap())];
    let (code, out, err) = vitals_env(&["devices", "--json"], &env);
    assert_eq!(code, 0, "{out}{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let names: Vec<&str> = v
        .as_array()
        .unwrap()
        .iter()
        // Na macOS přibudou skutečné simulátory z Xcode.
        .filter(|d| d["platform"] == "android")
        .map(|d| d["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Pixel_8_API_35", "Galaxy S23"]);

    let script = "echo \"serial: $ANDROID_SERIAL\"\necho 'BUILD SUCCESSFUL in 1s'";
    let dir = project_with_fake_gradle("android-only", script);
    let p = dir.path().to_str().unwrap();
    // Dvě zařízení bez --device: srozumitelná chyba ještě před buildem.
    let (code, _, err) = vitals_env(&["-C", p, "run", "--no-check"], &env);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("víc Android zařízení"), "{err}");
    // --device podle názvu: Gradle dostane ANDROID_SERIAL.
    let (_, out, err) = vitals_env(
        &[
            "-C",
            p,
            "run",
            "--device",
            "galaxy s23",
            "--no-check",
            "--verbose",
        ],
        &env,
    );
    assert!(out.contains("serial: R58M123"), "{out}{err}");
    let (code, _, err) = vitals_env(&["-C", p, "run", "ios", "--device", "R58M123"], &env);
    assert_eq!(code, 2);
    assert!(err.contains("Android zařízení"), "{err}");
}

#[cfg(unix)]
#[test]
fn build_profile_shows_slowest_tasks_and_tips() {
    let script = "printf ':shared:linkDebugFrameworkIosArm64\\t1000\\t31000\\tEXECUTED\\n:app:kaptDebugKotlin\\t1000\\t9000\\tEXECUTED\\n:app:preBuild\\t1000\\t1001\\tUP-TO-DATE\\n' > \"$VITALS_PROFILE_OUT\"\necho \"args: $*\"\necho 'BUILD SUCCESSFUL in 30s'";
    let dir = project_with_fake_gradle("no-ui", script);
    let p = dir.path().to_str().unwrap();
    let (code, out, err) = vitals(&["-C", p, "build", "--profile", "--no-check", "--verbose"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("-I"), "{out}");
    assert!(err.contains("Nejpomalejší tasky"), "{err}");
    assert!(err.contains(":shared:linkDebugFrameworkIosArm64"), "{err}");
    assert!(err.contains("linkování Kotlin/Native"), "{err}");
    assert!(err.contains("kapt"), "{err}");
    assert!(dir
        .path()
        .join(".vitals/profile/vitals-profile.init.gradle")
        .exists());
}

#[test]
fn ci_writes_gitlab_config_and_shows_diff_before_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&fixture("compose-mp"), dir.path());
    let root = dir.path().to_str().unwrap();

    let (code, out, err) = vitals(&["-C", root, "ci"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("GitLab CI pro Kotlin Multiplatform"), "{out}");
    assert!(
        out.contains("android:test") && out.contains("ios:build"),
        "{out}"
    );
    let file = dir.path().join(".gitlab-ci.yml");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("vitals test ios"), "{text}");
    assert!(text.contains("-scheme iosApp"), "{text}");

    // Podruhé už není co měnit.
    let (code, out, _) = vitals(&["-C", root, "ci"]);
    assert_eq!(code, 0);
    assert!(out.contains("je aktuální"), "{out}");

    // Ruční úprava: bez terminálu a bez --yes nic nepřepíše a ukáže rozdíl.
    std::fs::write(&file, text.replace("vitals check", "vitals check --fast")).unwrap();
    let (code, out, _) = vitals(&["-C", root, "ci"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("-     - vitals check --fast"), "{out}");
    assert!(out.contains("+     - vitals check\n"), "{out}");
    assert!(std::fs::read_to_string(&file).unwrap().contains("--fast"));

    let (code, _, _) = vitals(&["-C", root, "ci", "--yes"]);
    assert_eq!(code, 0);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
}

#[test]
fn ci_github_for_android_only_project() {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&fixture("android-only"), dir.path());
    let root = dir.path().to_str().unwrap();
    let (code, out, err) = vitals(&["-C", root, "ci", "--github"]);
    assert_eq!(code, 0, "{out}{err}");
    let text = std::fs::read_to_string(dir.path().join(".github/workflows/vitals.yml")).unwrap();
    assert!(text.contains("runs-on: ubuntu-latest"), "{text}");
    assert!(text.contains("vitals test android"), "{text}");
    assert!(!text.contains("macos"), "{text}");
    assert!(!dir.path().join(".gitlab-ci.yml").exists());
}

#[test]
fn ci_print_for_ios_only_project() {
    let p = fixture("ios-only");
    let (code, out, _) = vitals(&["-C", p.to_str().unwrap(), "ci", "--print"]);
    assert_eq!(code, 0);
    assert!(out.contains("extends: .macos"), "{out}");
    assert!(out.contains("vitals build"), "{out}");
    assert!(!out.contains("android"), "{out}");
    assert!(!out.contains("GRADLE_USER_HOME"), "{out}");
}

#[test]
fn rules_json_lists_unique_rules_for_every_area() {
    let (code, out, err) = vitals(&["rules", "--json"]);
    assert_eq!(code, 0, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let rules = v.as_array().expect("pole pravidel");
    assert!(rules.len() >= 60, "{}", rules.len());
    let mut ids: Vec<String> = rules
        .iter()
        .map(|r| r["id"].as_str().expect("id").to_string())
        .collect();
    let total = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), total, "duplicitní ID pravidel");
    for prefix in ["BUILD-", "DEPS-", "IOS-", "AND-", "UI-", "TEST-"] {
        assert!(ids.iter().any(|i| i.starts_with(prefix)), "chybí {prefix}");
    }
    let (code, out, _) = vitals(&["rules"]);
    assert_eq!(code, 0);
    assert!(out.contains("BUILD-001"), "{out}");
}

#[cfg(unix)]
#[test]
fn gradle_passes_arguments_through() {
    let dir = project_with_fake_gradle(
        "android-only",
        "echo \"args: $*\"\necho 'BUILD SUCCESSFUL in 1s'",
    );
    let p = dir.path().to_str().unwrap();
    let (code, out, err) = vitals(&[
        "-C",
        p,
        "gradle",
        "--verbose",
        ":app:dependencies",
        "--configuration",
        "debugRuntimeClasspath",
    ]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("args: :app:dependencies --configuration debugRuntimeClasspath"),
        "{out}"
    );
}

#[cfg(unix)]
#[test]
fn failed_gradle_task_returns_non_zero() {
    let dir = project_with_fake_gradle(
        "android-only",
        "echo \"Task 'nope' not found in root project 'AndroidOnly'.\" >&2\necho 'BUILD FAILED in 1s'\nexit 1",
    );
    let (code, out, err) = vitals(&["-C", dir.path().to_str().unwrap(), "gradle", "nope"]);
    assert_ne!(code, 0, "{out}{err}");
    assert!(format!("{out}{err}").contains("nope"), "{out}{err}");
}

/// SDK s falešným adb a emulátorem. Emulátor po spuštění „připojí“ emulator-5556
/// (adb ho čte ze souboru) a zapíše své argumenty.
#[cfg(unix)]
fn fake_emulator_sdk(emulator_body: &str) -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;
    let sdk = tempfile::tempdir().unwrap();
    let state = sdk.path().join("state");
    let tools = sdk.path().join("platform-tools");
    let emu_dir = sdk.path().join("emulator");
    std::fs::create_dir_all(&tools).unwrap();
    std::fs::create_dir_all(&emu_dir).unwrap();
    let adb = format!(
        "#!/bin/sh\n\
if [ \"$1\" = \"-s\" ]; then shift; shift; fi\n\
case \"$1 $2\" in\n\
  \"devices -l\") echo 'List of devices attached'; if [ -f '{s}' ]; then echo 'emulator-5556 device product:sdk model:sdk_gphone64 transport_id:3'; fi ;;\n\
  \"emu avd\") echo Pixel_Cold; echo OK ;;\n\
  \"shell getprop\") if [ \"$3\" = sys.boot_completed ]; then echo 1; else echo 15; fi ;;\n\
  *) exit 0 ;;\n\
esac\n",
        s = state.display()
    );
    let emulator = format!(
        "#!/bin/sh\n\
if [ \"$1\" = \"-list-avds\" ]; then echo Pixel_Cold; exit 0; fi\n\
echo \"$*\" > '{a}'\n\
{emulator_body}\n",
        a = sdk.path().join("emulator-args").display()
    )
    .replace("STATE", &state.display().to_string());
    for (path, body) in [
        (tools.join("adb"), adb),
        (emu_dir.join("emulator"), emulator),
    ] {
        std::fs::write(&path, body).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    sdk
}

#[cfg(unix)]
#[test]
fn devices_boot_starts_avd_headless_with_extra_args() {
    let sdk = fake_emulator_sdk("touch 'STATE'\nsleep 30");
    let home = sdk.path().to_str().unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_vitals"));
    cmd.args(["devices", "boot", "Pixel_Cold"])
        .env("NO_COLOR", "1")
        .env("ANDROID_HOME", home)
        .env(
            "VITALS_EMULATOR_ARGS",
            "-gpu swiftshader_indirect -no-snapshot",
        )
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY");
    let out = cmd.output().unwrap();
    let (stdout, stderr) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    assert_eq!(out.status.code(), Some(0), "{stdout}{stderr}");
    assert!(stderr.contains("emulator-5556"), "{stderr}");
    let args = std::fs::read_to_string(sdk.path().join("emulator-args")).unwrap();
    assert!(
        args.contains("-avd Pixel_Cold -gpu swiftshader_indirect -no-snapshot"),
        "{args}"
    );
    if cfg!(target_os = "linux") {
        assert!(
            args.contains("-no-window"),
            "bez displeje chybí -no-window: {args}"
        );
    }
}

#[cfg(unix)]
#[test]
fn emulator_that_exits_immediately_fails_fast() {
    let sdk = fake_emulator_sdk("echo 'PANIC: Missing emulator engine' >&2\nexit 1");
    let start = std::time::Instant::now();
    let (code, out, err) = vitals_env(
        &["devices", "boot", "Pixel_Cold"],
        &[("ANDROID_HOME", sdk.path().to_str().unwrap())],
    );
    assert_ne!(code, 0, "{out}{err}");
    assert!(err.contains("hned skončil"), "{err}");
    assert!(
        start.elapsed() < std::time::Duration::from_secs(30),
        "čekal celý timeout"
    );
}

#[cfg(unix)]
#[test]
fn devices_lists_stopped_avd_and_run_device_boots_it() {
    let sdk = fake_emulator_sdk("touch 'STATE'\nsleep 30");
    let env = [("ANDROID_HOME", sdk.path().to_str().unwrap())];
    let (code, out, err) = vitals_env(&["devices", "--json"], &env);
    assert_eq!(code, 0, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let avd = v
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["name"] == "Pixel_Cold")
        .expect("vypnutý AVD v seznamu");
    assert_eq!(avd["online"], false);
    assert_eq!(avd["kind"], "emulator");

    let script = "echo \"serial: $ANDROID_SERIAL\"\necho 'BUILD SUCCESSFUL in 1s'";
    let dir = project_with_fake_gradle("android-only", script);
    let (code, out, err) = vitals_env(
        &[
            "-C",
            dir.path().to_str().unwrap(),
            "run",
            "--device",
            "pixel_cold",
            "--no-check",
            "--verbose",
        ],
        &env,
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(err.contains("Startuji emulátor"), "{err}");
    assert!(out.contains("serial: emulator-5556"), "{out}{err}");
}
