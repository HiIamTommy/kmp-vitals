//! Kontroly nad testovacími projekty ve `fixtures/`.

use std::collections::BTreeSet;
use std::path::PathBuf;

use vitals_core::report::RunOptions;
use vitals_core::ui::SharedUiMode;
use vitals_core::{all_rules, Config, Project, Report};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn report(name: &str) -> Report {
    let project = Project::load(&fixture(name)).expect("fixture jde načíst");
    Report::run(
        &project,
        &all_rules(),
        &Config::default(),
        &RunOptions::default(),
    )
}

fn rule_ids(r: &Report) -> BTreeSet<&str> {
    r.findings.iter().map(|f| f.rule.as_str()).collect()
}

#[test]
fn no_ui_project_model() {
    let p = Project::load(&fixture("no-ui")).unwrap();
    assert_eq!(p.shared_ui.mode, SharedUiMode::None);
    assert_eq!(p.kotlin_version().unwrap().to_string(), "2.0.21");
    assert_eq!(p.gradle_version().unwrap().to_string(), "8.4");
    assert_eq!(p.agp_version().unwrap().to_string(), "8.7.3");
    let shared = p.module(":shared").unwrap();
    assert!(shared.is_multiplatform());
    let targets: Vec<_> = shared
        .script
        .as_ref()
        .unwrap()
        .targets
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(targets, ["androidTarget", "jvm", "iosX64", "iosArm64"]);
    let app = p.module(":androidApp").unwrap();
    assert_eq!(app.application_id().as_deref(), Some("com.example.noui"));
    assert_eq!(p.ios_apps.len(), 1);
}

#[test]
fn no_ui_findings() {
    let r = report("no-ui");
    let expected: BTreeSet<&str> = [
        "BUILD-002", // Gradle 8.4 a AGP 8.7
        "BUILD-007", // kotlinOptions
        "BUILD-009", // ruční dependsOn
        "BUILD-010", // chybí iosSimulatorArm64
        "BUILD-011", // -Xmx1g
        "BUILD-012", // vypnuté cache
        "BUILD-013", // cacheKind=none
        "BUILD-014", // retrofit s verzí natvrdo
        "BUILD-015", // unused-lib
        "BUILD-016", // prázdný jvmMain
        "BUILD-017", // enableGranularSourceSetsMetadata
        "DEPS-001",  // gson, retrofit
        "DEPS-002",  // java.time v commonMain
        "DEPS-003",  // junit v commonTest
        "DEPS-004",  // room 2.6.1 v commonMain
    ]
    .into();
    assert_eq!(rule_ids(&r), expected, "{}", r.to_json());

    let deps001: Vec<_> = r.findings.iter().filter(|f| f.rule == "DEPS-001").collect();
    assert_eq!(deps001.len(), 2);
    let unused: Vec<_> = r
        .findings
        .iter()
        .filter(|f| f.rule == "BUILD-015")
        .map(|f| f.message.as_str())
        .collect();
    assert_eq!(unused, ["Knihovna `unused-lib` se nikde nepoužívá."]);
    // Android závislost v androidMain nesmí být hlášená.
    assert!(!r
        .findings
        .iter()
        .any(|f| f.message.contains("androidx.core")));
    let java_time = r.findings.iter().find(|f| f.rule == "DEPS-002").unwrap();
    assert_eq!(
        java_time.location.as_ref().unwrap().to_string(),
        "shared/src/commonMain/kotlin/com/example/Greeting.kt:3"
    );
    assert!(r.score < 50);
}

#[test]
fn compose_mp_is_healthy() {
    let r = report("compose-mp");
    assert!(r.findings.is_empty(), "{}", r.to_json());
    assert_eq!(r.score, 100);
    assert_eq!(r.project.shared_ui.mode, SharedUiMode::Full);
    assert_eq!(r.project.compose_multiplatform.as_deref(), Some("1.7.3"));
}

#[test]
fn json_report_shape() {
    let r = report("no-ui");
    let v: serde_json::Value = serde_json::from_str(&r.to_json()).unwrap();
    assert!(v["score"].is_number());
    assert_eq!(v["project"]["shared_ui"]["mode"], "none");
    assert_eq!(v["areas"][0]["area"], "build");
    assert_eq!(v["findings"][0]["severity"], "error");
}
