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

#[test]
fn android_only_project_model() {
    use vitals_core::{ModuleKind, ProjectKind};
    let p = Project::load(&fixture("android-only")).unwrap();
    assert_eq!(p.kind, ProjectKind::Android);
    assert!(!p.is_multiplatform());
    assert!(!p.has_ios());
    assert_eq!(p.module(":app").unwrap().kind, ModuleKind::AndroidApp);
    assert_eq!(p.module(":core").unwrap().kind, ModuleKind::AndroidLibrary);
    assert_eq!(p.android_modules().count(), 2);
    assert_eq!(p.shared_ui.mode, SharedUiMode::None);
    assert_eq!(p.kotlin_version().unwrap().to_string(), "2.1.0");

    assert_eq!(
        Project::load(&fixture("compose-mp")).unwrap().kind,
        ProjectKind::Multiplatform
    );
}

#[test]
fn android_only_is_healthy_and_skips_kmp_rules() {
    let r = report("android-only");
    assert!(r.findings.is_empty(), "{}", r.to_json());
    assert_eq!(r.score, 100);
    // Oblast deps má jen KMP pravidla, v čistém Androidu se nehodnotí.
    let areas: Vec<_> = r.areas.iter().map(|a| a.area.as_str()).collect();
    assert_eq!(areas, ["build"]);
    let v: serde_json::Value = serde_json::from_str(&r.to_json()).unwrap();
    assert_eq!(v["project"]["kind"], "android");
}

/// Kopie testovacího projektu do dočasné složky, aby šla upravit.
fn copy_fixture(name: &str) -> tempfile::TempDir {
    fn copy(from: &std::path::Path, to: &std::path::Path) {
        for e in std::fs::read_dir(from).unwrap().flatten() {
            let t = to.join(e.file_name());
            if e.file_type().unwrap().is_dir() {
                std::fs::create_dir_all(&t).unwrap();
                copy(&e.path(), &t);
            } else {
                std::fs::copy(e.path(), &t).unwrap();
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    copy(&fixture(name), dir.path());
    dir
}

#[test]
fn android_only_reports_general_problems() {
    let dir = copy_fixture("android-only");
    let app = dir.path().join("app/build.gradle.kts");
    // Na Windows je fixture po checkoutu s CRLF, úpravy níž počítají s LF.
    let script = std::fs::read_to_string(&app)
        .unwrap()
        .replace("\r\n", "\n")
        .replace("    alias(libs.plugins.composeCompiler)\n", "")
        .replace(
            "    buildFeatures {",
            "    kotlinOptions {\n        jvmTarget = \"17\"\n    }\n    buildFeatures {",
        );
    std::fs::write(&app, script).unwrap();
    std::fs::write(
        dir.path().join("gradle.properties"),
        "org.gradle.jvmargs=-Xmx1g\n",
    )
    .unwrap();

    let project = Project::load(dir.path()).unwrap();
    let r = Report::run(
        &project,
        &all_rules(),
        &Config::default(),
        &RunOptions::default(),
    );
    let expected: BTreeSet<&str> = ["BUILD-004", "BUILD-007", "BUILD-011", "BUILD-012"].into();
    assert_eq!(rule_ids(&r), expected, "{}", r.to_json());
}

#[test]
fn ios_only_project_model() {
    use vitals_core::xcode::DependencyManager;
    use vitals_core::ProjectKind;
    let p = Project::load(&fixture("ios-only")).unwrap();
    assert_eq!(p.kind, ProjectKind::Ios);
    assert!(!p.is_gradle());
    assert!(p.has_ios());
    assert!(p.modules.is_empty());
    assert_eq!(p.name().as_deref(), Some("Notes"));
    assert_eq!(p.ios_apps.len(), 1);
    let app = &p.ios_apps[0];
    assert_eq!(app.dir, PathBuf::new());
    assert_eq!(app.xcodeproj, Some(PathBuf::from("Notes.xcodeproj")));
    assert_eq!(app.schemes, ["Notes"]);
    assert_eq!(app.swift_files.len(), 3);
    assert_eq!(app.dependency_managers(), [DependencyManager::Spm]);
    assert!(app.pbxproj.as_ref().unwrap().has_test_target());

    // Načte se i z podsložky.
    let sub = Project::load(&fixture("ios-only").join("Notes")).unwrap();
    assert_eq!(sub.root, p.root);
}

#[test]
fn ios_only_is_healthy_and_runs_only_ios_rules() {
    let r = report("ios-only");
    assert!(r.findings.is_empty(), "{}", r.to_json());
    let areas: Vec<_> = r.areas.iter().map(|a| a.area.as_str()).collect();
    assert_eq!(areas, ["ios"]);
    let v: serde_json::Value = serde_json::from_str(&r.to_json()).unwrap();
    assert_eq!(v["project"]["kind"], "ios");
    assert_eq!(v["project"]["ios_deployment_target"], "16.0");
    assert_eq!(v["project"]["swift"], "5.0");
    assert_eq!(v["project"]["ios_dependencies"][0], "spm");
}

#[test]
fn ios_only_reports_problems() {
    let dir = copy_fixture("ios-only");
    let root = dir.path();
    let pbx = root.join("Notes.xcodeproj/project.pbxproj");
    let text = std::fs::read_to_string(&pbx)
        .unwrap()
        .replace("\r\n", "\n")
        .replacen("IPHONEOS_DEPLOYMENT_TARGET = 16.0;", "IPHONEOS_DEPLOYMENT_TARGET = 11.0;", 1)
        .replacen("SWIFT_VERSION = 5.0;", "SWIFT_VERSION = 4.2;", 1)
        .replace("kind = upToNextMajorVersion;", "kind = branch;\n\t\t\t\tbranch = main;")
        .replace(
            "\t\t\tbuildPhases = (\n\t\t\t);\n\t\t\tname = Notes;",
            "\t\t\tbuildPhases = (\n\t\t\t\tAA0000000000000000000060,\n\t\t\t);\n\t\t\tname = Notes;",
        )
        .replace(
            "/* Begin XCBuildConfiguration section */",
            "/* Begin PBXShellScriptBuildPhase section */\n\t\tAA0000000000000000000060 /* Compile Kotlin Framework */ = {\n\t\t\tisa = PBXShellScriptBuildPhase;\n\t\t\tname = \"Compile Kotlin Framework\";\n\t\t\tshellScript = \"cd \\\"$SRCROOT/..\\\"\\n./gradlew :shared:embedAndSignAppleFrameworkForXcode\\n\";\n\t\t};\n/* End PBXShellScriptBuildPhase section */\n\n/* Begin XCBuildConfiguration section */",
        );
    std::fs::write(&pbx, text).unwrap();
    std::fs::remove_dir_all(root.join("Notes.xcodeproj/project.xcworkspace")).unwrap();
    std::fs::write(
        root.join("Podfile"),
        "platform :ios, '16.0'\ntarget 'Notes' do\nend\n",
    )
    .unwrap();

    let project = Project::load(root).unwrap();
    let r = Report::run(
        &project,
        &all_rules(),
        &Config::default(),
        &RunOptions::default(),
    );
    let expected: BTreeSet<&str> = [
        "IOS-001", // chybí Package.resolved
        "IOS-002", // balíček na větvi
        "IOS-003", // Podfile bez Podfile.lock a .xcworkspace
        "IOS-004", // 11.0 vs 16.0
        "IOS-005", // 11.0 < 12.0
        "IOS-006", // Swift 4.2
        "IOS-007", // sandboxing + gradlew
    ]
    .into();
    assert_eq!(rule_ids(&r), expected, "{}", r.to_json());
    let sandbox = r.findings.iter().find(|f| f.rule == "IOS-007").unwrap();
    assert!(
        sandbox.message.contains("Compile Kotlin Framework"),
        "{}",
        sandbox.message
    );

    // .gitignore, který vyřazuje Package.resolved, je taky problém.
    std::fs::write(
        root.join(".gitignore"),
        "xcuserdata/\n*.xcworkspace/xcshareddata/swiftpm/Package.resolved\n",
    )
    .unwrap();
    let project = Project::load(root).unwrap();
    let r = Report::run(
        &project,
        &all_rules(),
        &Config::default(),
        &RunOptions::default(),
    );
    let f = r.findings.iter().find(|f| f.rule == "IOS-001").unwrap();
    assert_eq!(f.location.as_ref().unwrap().to_string(), ".gitignore:2");
}

#[test]
fn swift_package_only_project() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("Package.swift"),
        "// swift-tools-version:5.3\nimport PackageDescription\nlet package = Package(\n    name: \"Kit\",\n    dependencies: [\n        .package(url: \"https://github.com/a/b\", branch: \"main\"),\n    ]\n)\n",
    )
    .unwrap();
    let project = Project::load(dir.path()).unwrap();
    assert_eq!(project.name().as_deref(), Some("Kit"));
    let r = Report::run(
        &project,
        &all_rules(),
        &Config::default(),
        &RunOptions::default(),
    );
    // Knihovna Package.resolved commitovat nemusí, IOS-001 se proto nehlásí.
    let expected: BTreeSet<&str> = ["IOS-002", "IOS-006"].into();
    assert_eq!(rule_ids(&r), expected, "{}", r.to_json());
}

#[test]
fn empty_folder_is_not_a_project() {
    let dir = tempfile::tempdir().unwrap();
    let err = Project::load(dir.path()).unwrap_err().to_string();
    assert!(
        err.contains("settings.gradle") && err.contains(".xcodeproj"),
        "{err}"
    );
}
