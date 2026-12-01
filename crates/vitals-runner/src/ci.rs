//! `vitals ci`: vygeneruje CI konfiguraci podle projektu. Primárně GitLab CI
//! (`.gitlab-ci.yml`), druhotně GitHub Actions (`.github/workflows/vitals.yml`).
//!
//! Joby volají Vitals (stáhne se z GitHub Releases ve stejné verzi), takže CI dělá totéž
//! co `vitals check`, `vitals lint`, `vitals test` a `vitals build` na počítači a chyby
//! vypisuje stejně čitelně. Android a Gradle běží na Linuxu, iOS na macOS runneru,
//! SwiftLint v Linux kontejneru (je levnější než macOS).

use std::path::{Path, PathBuf};

use vitals_core::{Config, Project};

use crate::ios::{self, XcodeAction, XcodeContainer};
use crate::lint::{self, LintScope};

/// Odkud se Vitals v CI stahuje.
pub const RELEASES_URL: &str = "https://github.com/HiIamTommy/kmp-vitals/releases/download";
/// Docker image s Android SDK a JDK 17; tag je API level.
pub const ANDROID_IMAGE: &str = "ghcr.io/cirruslabs/android-sdk";
pub const SWIFTLINT_IMAGE: &str = "ghcr.io/realm/swiftlint:0.65.1";
/// GitLab hosted macOS runner (gitlab.com, Premium/Ultimate).
pub const GITLAB_MACOS_IMAGE: &str = "macos-15-xcode-16";
pub const GITLAB_MACOS_TAG: &str = "saas-macos-medium-m1";
pub const GITHUB_MACOS: &str = "macos-15";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    GitLab,
    GitHub,
}

impl Provider {
    /// Kam se konfigurace zapíše (relativně ke kořeni projektu).
    pub fn file(self) -> PathBuf {
        match self {
            Provider::GitLab => PathBuf::from(".gitlab-ci.yml"),
            Provider::GitHub => Path::new(".github").join("workflows").join("vitals.yml"),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Provider::GitLab => "GitLab CI",
            Provider::GitHub => "GitHub Actions",
        }
    }
}

/// Gradle část (Android, KMP, JVM), běží na Linuxu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GradleJobs {
    pub android: bool,
    /// API level pro Docker image s Android SDK (z `compileSdk`).
    pub sdk: u32,
    /// Spustit `vitals lint android` (projekt má Android Lint, detekt, ktlint nebo Spotless).
    pub lint: bool,
    pub test: String,
    pub build: String,
    /// Soubory, které se k buildu uloží jako artefakty.
    pub outputs: Vec<String>,
    /// Version catalog existuje (klíč cache).
    pub catalog: bool,
}

/// iOS část, běží na macOS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IosJobs {
    /// Je potřeba JDK a Gradle (KMP).
    pub gradle: bool,
    /// Příkazy před testy a buildem (`pod install`).
    pub setup: Vec<String>,
    pub test: Option<String>,
    pub build: Option<String>,
}

/// Co CI udělá. Nezávislé na poskytovateli.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CiPlan {
    pub project_kind: &'static str,
    pub vitals_version: String,
    pub gradle: Option<GradleJobs>,
    pub ios: Option<IosJobs>,
    /// SwiftLint: složky, kde ho spustit (relativně ke kořeni).
    pub swiftlint: Vec<String>,
    /// Co se do CI nedostalo a proč.
    pub notes: Vec<String>,
}

const UNIT_TEST: &str = "com.apple.product-type.bundle.unit-test";
const UI_TEST: &str = "com.apple.product-type.bundle.ui-testing";

pub fn plan(project: &Project, config: &Config) -> CiPlan {
    let mut notes = Vec::new();
    let gradle = project.is_gradle().then(|| gradle_jobs(project));
    let ios = if project.has_ios() {
        ios_jobs(project, config, &mut notes)
    } else {
        None
    };

    let mut swiftlint = Vec::new();
    if project.root.join(".swiftlint.yml").is_file() {
        swiftlint.push(".".to_string());
    } else {
        for app in &project.ios_apps {
            if app.swift_files.is_empty() {
                continue;
            }
            let dir = rel(&app.dir);
            if project.root.join(&app.dir).join(".swiftlint.yml").is_file() {
                swiftlint.push(dir);
            }
        }
    }
    if swiftlint.is_empty() && project.ios_apps.iter().any(|a| !a.swift_files.is_empty()) {
        notes.push(
            "SwiftLint vynechán: projekt nemá .swiftlint.yml (přidej ho a spusť `vitals ci` znovu)."
                .into(),
        );
    }

    CiPlan {
        project_kind: project.kind.label(),
        vitals_version: env!("CARGO_PKG_VERSION").to_string(),
        gradle,
        ios,
        swiftlint,
        notes,
    }
}

fn gradle_jobs(project: &Project) -> GradleJobs {
    let android = project.has_android();
    let catalog = project.catalog.as_ref().map(|c| &c.value);
    let sdk = project
        .modules
        .iter()
        .filter(|m| m.has_android_part())
        .filter_map(|m| m.android_int(&["compileSdk", "compileSdkVersion"], catalog))
        .map(|(v, _)| v)
        .max()
        .map(|v| v.clamp(33, 36))
        .unwrap_or(35);
    let lint = !lint::plan_lint(project, LintScope::Android, false, None)
        .gradle_tasks
        .is_empty();
    let (test, build, outputs) = if android {
        (
            "vitals test android".to_string(),
            "vitals build".to_string(),
            vec!["**/build/outputs/apk/**/*.apk".to_string()],
        )
    } else {
        (
            "vitals test".to_string(),
            "vitals build".to_string(),
            vec!["**/build/libs/*.jar".to_string()],
        )
    };
    GradleJobs {
        android,
        sdk,
        lint,
        test,
        build,
        outputs,
        catalog: project.root.join("gradle/libs.versions.toml").is_file(),
    }
}

fn ios_jobs(project: &Project, config: &Config, notes: &mut Vec<String>) -> Option<IosJobs> {
    let kmp = project.is_gradle();
    let mut setup = Vec::new();
    for app in &project.ios_apps {
        if app.podfile.is_some() && !project.root.join(&app.dir).join("Pods").is_dir() {
            let dir = rel(&app.dir);
            setup.push(if dir == "." {
                "pod install".to_string()
            } else {
                format!("pod install --project-directory={}", shell_quote(&dir))
            });
        }
    }

    let ios_plan = ios::plan_ios(project, config, None, None, false).ok();
    let (test, build) = if kmp {
        // KMP: testy sdíleného kódu na simulátoru přes Gradle, aplikaci postaví xcodebuild
        // (build fáze projektu zavolá Gradle a přibalí framework).
        let test = Some("vitals test ios".to_string());
        let build = ios_plan.map(|p| xcodebuild_line(&p));
        if project.ios_apps.is_empty() {
            notes.push(
                "iOS aplikace (Xcode projekt) v repozitáři není, CI na macOS jen testuje sdílený kód."
                    .into(),
            );
        }
        (test, build)
    } else {
        let has_tests = project.ios_apps.iter().any(|a| {
            a.pbxproj.as_ref().is_some_and(|p| {
                p.product_types
                    .iter()
                    .any(|t| t == UNIT_TEST || t == UI_TEST)
            }) || (a.package.is_some()
                && std::fs::read_to_string(project.root.join(&a.dir).join("Package.swift"))
                    .is_ok_and(|t| t.contains(".testTarget(")))
        });
        if !has_tests {
            notes.push("iOS testy vynechány: Xcode projekt nemá testovací target.".into());
        }
        (
            has_tests.then(|| "vitals test".to_string()),
            ios_plan.is_some().then(|| "vitals build".to_string()),
        )
    };
    if test.is_none() && build.is_none() {
        return None;
    }
    Some(IosJobs {
        gradle: kmp,
        setup,
        test,
        build,
    })
}

/// `xcodebuild ... build` pro obecný simulátor, bez podepisování.
fn xcodebuild_line(plan: &ios::IosPlan) -> String {
    let args = plan.args_for(XcodeAction::Build, None);
    let mut line = String::new();
    if let XcodeContainer::Package { dir, .. } = &plan.container {
        if !dir.as_os_str().is_empty() {
            line.push_str(&format!("cd {} && ", shell_quote(&rel(dir))));
        }
    }
    line.push_str("xcodebuild");
    for a in args {
        line.push(' ');
        line.push_str(&shell_quote(&a));
    }
    line
}

fn rel(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    if s.is_empty() {
        ".".into()
    } else {
        s
    }
}

fn shell_quote(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-./=:,+@%".contains(c));
    if plain {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

/// Položka YAML seznamu: když by ji YAML četl jinak než jako text, dá ji do uvozovek.
fn yaml_str(s: &str) -> String {
    let risky = s.contains(": ")
        || s.contains(" #")
        || s.starts_with(|c: char| "!&*{}[]|>'\"%@`#,?-:".contains(c))
        || s.ends_with(':');
    if risky {
        serde_json::to_string(s).unwrap()
    } else {
        s.to_string()
    }
}

/// Skript, který stáhne Vitals pro OS a architekturu runneru a přidá ho do PATH.
fn install_script(indent: &str, path_line: &str) -> String {
    let lines = [
        "case \"$(uname -s)-$(uname -m)\" in".to_string(),
        "  Linux-x86_64) t=x86_64-unknown-linux-musl ;;".to_string(),
        "  Linux-aarch64) t=aarch64-unknown-linux-musl ;;".to_string(),
        "  Darwin-arm64) t=aarch64-apple-darwin ;;".to_string(),
        "  *) t=x86_64-apple-darwin ;;".to_string(),
        "esac".to_string(),
        "command -v curl >/dev/null || apk add --no-cache curl 2>/dev/null || { apt-get update -qq && apt-get install -y -qq curl; }".to_string(),
        format!(
            "curl -fsSL \"{RELEASES_URL}/v$VITALS_VERSION/vitals-$t.tar.gz\" | tar -xz -C \"${{TMPDIR:-/tmp}}\""
        ),
        path_line.to_string(),
    ];
    lines
        .iter()
        .map(|l| format!("{indent}{l}\n"))
        .collect::<String>()
}

const JDK_ON_MAC: &str = "/usr/libexec/java_home -v 17+ >/dev/null 2>&1 || { brew install --quiet openjdk@17 && export JAVA_HOME=\"$(brew --prefix openjdk@17)/libexec/openjdk.jdk/Contents/Home\"; }";

impl CiPlan {
    /// Joby, které CI bude mít (pro výpis).
    pub fn jobs(&self) -> Vec<(String, String)> {
        let mut out = vec![(
            "check".to_string(),
            "vitals check (kontrola projektu)".to_string(),
        )];
        if let Some(g) = &self.gradle {
            let p = if g.android { "android" } else { "gradle" };
            if g.lint {
                out.push((format!("{p}:lint"), "vitals lint android".into()));
            }
            out.push((format!("{p}:test"), g.test.clone()));
            out.push((format!("{p}:build"), g.build.clone()));
        }
        if !self.swiftlint.is_empty() {
            out.push(("ios:swiftlint".into(), "swiftlint (Linux kontejner)".into()));
        }
        if let Some(i) = &self.ios {
            if let Some(t) = &i.test {
                out.push(("ios:test".into(), format!("{t} (macOS)")));
            }
            if i.build.is_some() {
                out.push((
                    "ios:build".into(),
                    "xcodebuild pro simulátor (macOS)".into(),
                ));
            }
        }
        out
    }

    pub fn render(&self, provider: Provider) -> String {
        match provider {
            Provider::GitLab => self.gitlab(),
            Provider::GitHub => self.github(),
        }
    }

    fn gitlab(&self) -> String {
        let mut y = String::new();
        y.push_str(&format!(
            "# CI pro {} projekt, vygenerováno `vitals ci` (Vitals {}).\n\
             # Klidně upravujte. `vitals ci` při dalším spuštění ukáže rozdíl, než něco přepíše.\n",
            self.project_kind, self.vitals_version
        ));
        if self.ios.is_some() {
            y.push_str(&format!(
                "#\n# iOS joby běží na macOS runneru. Na gitlab.com jsou hosted macOS runnery jen\n\
                 # pro Premium/Ultimate (tag {GITLAB_MACOS_TAG}). Pro vlastní Mac runner změňte\n\
                 # `tags` a `image` v `.macos`.\n"
            ));
        }
        y.push('\n');
        y.push_str("stages: [check, test, build]\n\n");
        y.push_str("variables:\n");
        y.push_str(&format!("  VITALS_VERSION: \"{}\"\n", self.vitals_version));
        if self.gradle.is_some() || self.ios.as_ref().is_some_and(|i| i.gradle) {
            y.push_str("  GRADLE_USER_HOME: \"$CI_PROJECT_DIR/.gradle-home\"\n");
            y.push_str("  GRADLE_OPTS: \"-Dorg.gradle.daemon=false\"\n");
        }
        if self.ios.as_ref().is_some_and(|i| i.gradle) {
            y.push_str("  KONAN_DATA_DIR: \"$CI_PROJECT_DIR/.konan\"\n");
        }
        y.push('\n');

        y.push_str(
            "# Stáhne Vitals pro OS a architekturu runneru.\n.vitals:\n  before_script:\n    - |\n",
        );
        y.push_str(&install_script(
            "      ",
            "export PATH=\"${TMPDIR:-/tmp}/vitals-$t:$PATH\"",
        ));
        y.push('\n');

        let gradle_cache = |catalog: bool, konan: bool| {
            let mut files = vec!["gradle/wrapper/gradle-wrapper.properties"];
            if catalog {
                files.push("gradle/libs.versions.toml");
            }
            let mut c = String::from("  cache:\n    key:\n      files:\n");
            for f in files {
                c.push_str(&format!("        - {f}\n"));
            }
            c.push_str("    paths:\n      - .gradle-home/caches/\n      - .gradle-home/wrapper/\n");
            if konan {
                c.push_str("      - .konan/\n");
            }
            c
        };

        if let Some(g) = &self.gradle {
            y.push_str(".gradle:\n  extends: .vitals\n");
            y.push_str(&format!("  image: {ANDROID_IMAGE}:{}\n", g.sdk));
            y.push_str(&gradle_cache(g.catalog, false));
            y.push('\n');
        }
        if let Some(i) = &self.ios {
            y.push_str(".macos:\n  extends: .vitals\n");
            y.push_str(&format!(
                "  image: {GITLAB_MACOS_IMAGE}\n  tags: [{GITLAB_MACOS_TAG}]\n"
            ));
            if i.gradle {
                let catalog = self.gradle.as_ref().is_some_and(|g| g.catalog);
                y.push_str(&gradle_cache(catalog, true));
            }
            y.push('\n');
        }

        y.push_str("check:\n  extends: .vitals\n  stage: check\n  image: alpine:3.20\n");
        y.push_str("  script:\n    - vitals check\n\n");

        if let Some(g) = &self.gradle {
            let p = if g.android { "android" } else { "gradle" };
            let reports = "  artifacts:\n    when: always\n    expire_in: 1 week\n";
            if g.lint {
                y.push_str(&format!(
                    "{p}:lint:\n  extends: .gradle\n  stage: test\n  script:\n    - vitals lint android\n{reports}    paths:\n      - \"**/build/reports/\"\n\n"
                ));
            }
            y.push_str(&format!(
                "{p}:test:\n  extends: .gradle\n  stage: test\n  script:\n    - {}\n{reports}    reports:\n      junit: \"**/build/test-results/**/TEST-*.xml\"\n\n",
                g.test
            ));
            y.push_str(&format!(
                "{p}:build:\n  extends: .gradle\n  stage: build\n  script:\n    - {}\n  artifacts:\n    expire_in: 1 week\n    paths:\n",
                g.build
            ));
            for o in &g.outputs {
                y.push_str(&format!("      - \"{o}\"\n"));
            }
            y.push('\n');
        }

        for dir in &self.swiftlint {
            let name = if self.swiftlint.len() == 1 {
                "ios:swiftlint".to_string()
            } else {
                format!("ios:swiftlint:{dir}")
            };
            y.push_str(&format!(
                "{name}:\n  stage: test\n  image: {SWIFTLINT_IMAGE}\n  script:\n"
            ));
            if dir == "." {
                y.push_str("    - swiftlint lint\n\n");
            } else {
                y.push_str(&format!(
                    "    - {}\n\n",
                    yaml_str(&format!("cd {} && swiftlint lint", shell_quote(dir)))
                ));
            }
        }

        if let Some(i) = &self.ios {
            let mut pre: Vec<String> = Vec::new();
            if i.gradle {
                pre.push(JDK_ON_MAC.to_string());
            }
            pre.extend(i.setup.iter().cloned());
            let mut job = |name: &str, stage: &str, cmd: &str, junit: bool| {
                y.push_str(&format!(
                    "{name}:\n  extends: .macos\n  stage: {stage}\n  script:\n"
                ));
                for l in pre.iter().map(String::as_str).chain([cmd]) {
                    y.push_str(&format!("    - {}\n", yaml_str(l)));
                }
                if junit {
                    y.push_str("  artifacts:\n    when: always\n    expire_in: 1 week\n    reports:\n      junit: \"**/build/test-results/**/TEST-*.xml\"\n");
                }
                y.push('\n');
            };
            if let Some(t) = &i.test {
                job("ios:test", "test", t, i.gradle);
            }
            if let Some(b) = &i.build {
                job("ios:build", "build", b, false);
            }
        }
        while y.ends_with("\n\n") {
            y.pop();
        }
        y
    }

    fn github(&self) -> String {
        let mut y = String::new();
        y.push_str(&format!(
            "# CI pro {} projekt, vygenerováno `vitals ci --github` (Vitals {}).\n\
             # Klidně upravujte. `vitals ci --github` při dalším spuštění ukáže rozdíl.\n\n",
            self.project_kind, self.vitals_version
        ));
        y.push_str("name: Vitals\n\non:\n  push:\n    branches: [main]\n  pull_request:\n\n");
        y.push_str(&format!(
            "env:\n  VITALS_VERSION: \"{}\"\n\n",
            self.vitals_version
        ));
        let install = format!(
            "      - name: Nainstalovat Vitals\n        run: |\n{}",
            install_script(
                "          ",
                "echo \"${TMPDIR:-/tmp}/vitals-$t\" >> \"$GITHUB_PATH\""
            )
        );
        let java = "      - uses: actions/setup-java@v4\n        with:\n          distribution: temurin\n          java-version: 17\n      - uses: gradle/actions/setup-gradle@v4\n";
        let checkout = "      - uses: actions/checkout@v5\n";
        let step = |name: &str, cmd: &str| {
            format!("      - name: {name}\n        run: {}\n", yaml_str(cmd))
        };

        y.push_str("jobs:\n");
        y.push_str("  check:\n    runs-on: ubuntu-latest\n    steps:\n");
        y.push_str(checkout);
        y.push_str(&install);
        y.push_str(&step("Kontrola projektu", "vitals check"));
        y.push('\n');

        if let Some(g) = &self.gradle {
            let p = if g.android { "android" } else { "gradle" };
            y.push_str(&format!(
                "  {p}:\n    needs: check\n    runs-on: ubuntu-latest\n    steps:\n"
            ));
            y.push_str(checkout);
            y.push_str(java);
            y.push_str(&install);
            if g.lint {
                y.push_str(&step("Lint", "vitals lint android"));
            }
            y.push_str(&step("Testy", &g.test));
            y.push_str(&step("Build", &g.build));
            y.push_str("      - uses: actions/upload-artifact@v4\n        if: always()\n        with:\n          name: reports\n          path: |\n            **/build/reports/\n            **/build/test-results/\n          if-no-files-found: ignore\n");
            y.push('\n');
        }

        if !self.swiftlint.is_empty() {
            y.push_str(&format!(
                "  swiftlint:\n    runs-on: ubuntu-latest\n    container: {SWIFTLINT_IMAGE}\n    steps:\n"
            ));
            y.push_str(checkout);
            for dir in &self.swiftlint {
                if dir == "." {
                    y.push_str(&step("SwiftLint", "swiftlint lint"));
                } else {
                    y.push_str(&format!(
                        "      - name: SwiftLint ({dir})\n        working-directory: {}\n        run: swiftlint lint\n",
                        yaml_str(dir)
                    ));
                }
            }
            y.push('\n');
        }

        if let Some(i) = &self.ios {
            y.push_str(&format!(
                "  ios:\n    needs: check\n    runs-on: {GITHUB_MACOS}\n    steps:\n"
            ));
            y.push_str(checkout);
            if i.gradle {
                y.push_str(java);
            }
            y.push_str(&install);
            for s in &i.setup {
                y.push_str(&step("CocoaPods", s));
            }
            if let Some(t) = &i.test {
                y.push_str(&step("Testy", t));
            }
            if let Some(b) = &i.build {
                y.push_str(&step("Build aplikace", b));
            }
            y.push('\n');
        }
        while y.ends_with("\n\n") {
            y.pop();
        }
        y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(
            shell_quote("iosApp/iosApp.xcodeproj"),
            "iosApp/iosApp.xcodeproj"
        );
        assert_eq!(
            shell_quote("generic/platform=iOS Simulator"),
            "'generic/platform=iOS Simulator'"
        );
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(yaml_str("vitals test"), "vitals test");
        assert_eq!(yaml_str("a: b"), "\"a: b\"");
    }

    fn sample(gradle: bool, ios: bool) -> CiPlan {
        CiPlan {
            project_kind: "Kotlin Multiplatform",
            vitals_version: "1.2.3".into(),
            gradle: gradle.then(|| GradleJobs {
                android: true,
                sdk: 35,
                lint: true,
                test: "vitals test android".into(),
                build: "vitals build".into(),
                outputs: vec!["**/build/outputs/apk/**/*.apk".into()],
                catalog: true,
            }),
            ios: ios.then(|| IosJobs {
                gradle,
                setup: vec![],
                test: Some("vitals test ios".into()),
                build: Some("xcodebuild -project iosApp/iosApp.xcodeproj -scheme iosApp -destination 'generic/platform=iOS Simulator' CODE_SIGNING_ALLOWED=NO build".into()),
            }),
            swiftlint: vec![],
            notes: vec![],
        }
    }

    #[test]
    fn gitlab_kmp_has_linux_and_macos_jobs() {
        let y = sample(true, true).render(Provider::GitLab);
        for needle in [
            "VITALS_VERSION: \"1.2.3\"",
            "image: ghcr.io/cirruslabs/android-sdk:35",
            "android:lint:",
            "android:test:",
            "android:build:",
            "ios:test:",
            "ios:build:",
            "tags: [saas-macos-medium-m1]",
            "KONAN_DATA_DIR",
            "gradle/libs.versions.toml",
            "junit: \"**/build/test-results/**/TEST-*.xml\"",
        ] {
            assert!(y.contains(needle), "chybí {needle}:\n{y}");
        }
        assert!(y.ends_with('\n') && !y.ends_with("\n\n"));
    }

    #[test]
    fn gitlab_android_only_has_no_macos() {
        let y = sample(true, false).render(Provider::GitLab);
        assert!(!y.contains("macos"), "{y}");
        assert!(!y.contains("KONAN"), "{y}");
    }

    #[test]
    fn github_ios_only_has_no_java() {
        let y = sample(false, true).render(Provider::GitHub);
        assert!(y.contains("runs-on: macos-15"), "{y}");
        assert!(!y.contains("setup-java"), "{y}");
        assert!(!y.contains("android"), "{y}");
    }
}
