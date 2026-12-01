//! Oblast `tests`: jestli projekt testy má a jestli jdou spustit na všech platformách.

use super::{resolved_dependencies, FnRule, Rule, RuleMeta, RuleScope};
use crate::finding::{Area, Finding, Severity};
use crate::project::{Module, Project};

const fn meta(
    id: &'static str,
    severity: Severity,
    title: &'static str,
    why: &'static str,
    docs: Option<&'static str>,
    scope: RuleScope,
) -> RuleMeta {
    RuleMeta {
        id,
        area: Area::Tests,
        severity,
        title,
        why,
        docs,
        fast: true,
        scope,
    }
}

pub fn rules() -> Vec<Box<dyn Rule>> {
    let list: Vec<FnRule> = vec![
        FnRule {
            meta: meta(
                "TEST-001",
                Severity::Info,
                "Sdílený kód bez testů v commonTest",
                "Testy ve commonTest se spouští na všech targetech (JVM, Android i iOS simulátor). Jsou to nejlevnější testy, které ověří sdílenou logiku na všech platformách naráz.",
                Some("https://kotlinlang.org/docs/multiplatform/multiplatform-run-tests.html"),
                RuleScope::Kmp,
            ),
            check: no_common_tests,
        },
        FnRule {
            meta: meta(
                "TEST-002",
                Severity::Warning,
                "commonTest nemá kotlin(\"test\")",
                "Bez závislosti kotlin(\"test\") ve commonTest nejsou k dispozici anotace @Test ani assert funkce a sdílené testy se nezkompilují.",
                Some("https://kotlinlang.org/api/core/kotlin-test/"),
                RuleScope::Kmp,
            ),
            check: missing_kotlin_test,
        },
        FnRule {
            meta: meta(
                "TEST-003",
                Severity::Info,
                "Android modul bez testů",
                "Modul má kód, ale ani unit testy (src/test) ani instrumentované testy (src/androidTest).",
                Some("https://developer.android.com/training/testing/fundamentals"),
                RuleScope::Android,
            ),
            check: android_module_without_tests,
        },
        FnRule {
            meta: meta(
                "TEST-004",
                Severity::Info,
                "iOS aplikace bez testovacího targetu",
                "Xcode projekt nemá unit ani UI testy, takže `xcodebuild test` (a `vitals test`) nemá co spustit.",
                Some("https://developer.apple.com/documentation/xcode/adding-unit-tests-to-your-existing-project"),
                RuleScope::IosOnly,
            ),
            check: ios_without_test_target,
        },
    ];
    list.into_iter()
        .map(|r| Box::new(r) as Box<dyn Rule>)
        .collect()
}

fn code_files(m: &Module, set: &str) -> usize {
    m.source_sets.get(set).map_or(0, |s| s.code_file_count())
}

fn no_common_tests(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for m in p.multiplatform_modules() {
        let main = code_files(m, "commonMain");
        if main == 0 || code_files(m, "commonTest") > 0 {
            continue;
        }
        let mut f = meta
            .finding(format!(
                "{} nemá žádný test ve commonTest (commonMain má souborů s kódem: {main}).",
                m.display_name()
            ))
            .fix("Vytvoř src/commonTest/kotlin, přidej `commonTest.dependencies { implementation(kotlin(\"test\")) }` a spusť `vitals test`.");
        if let Some(b) = &m.build_file {
            f = f.at(b.clone(), None);
        }
        out.push(f);
    }
    out
}

fn missing_kotlin_test(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for m in p.multiplatform_modules() {
        if code_files(m, "commonTest") == 0 {
            continue;
        }
        let has = resolved_dependencies(p, m).iter().any(|d| {
            d.source_set.as_deref() == Some("commonTest")
                && d.group == "org.jetbrains.kotlin"
                && d.name.starts_with("kotlin-test")
        });
        if has {
            continue;
        }
        let mut f = meta
            .finding(format!(
                "{} má testy ve commonTest, ale ne závislost kotlin(\"test\").",
                m.display_name()
            ))
            .fix("Do `commonTest.dependencies { }` přidej `implementation(kotlin(\"test\"))` (nebo `libs.kotlin.test`).");
        if let Some(b) = &m.build_file {
            f = f.at(b.clone(), None);
        }
        out.push(f);
    }
    out
}

/// Pod tímhle počtem souborů je modul tak malý (API, tenký obal aplikace), že
/// chybějící testy nestojí za hlášení.
const MIN_FILES_FOR_TESTS: usize = 3;

/// Moduly, které samy slouží testům nebo měření (`core:testing`, `data-test`, `benchmarks`).
fn is_test_support_module(m: &Module) -> bool {
    let p = m.path.to_ascii_lowercase();
    p.contains("test") || p.contains("benchmark") || p.contains("baselineprofile")
}

fn android_module_without_tests(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut untested: Vec<(&Module, usize)> = Vec::new();
    for m in p.android_modules() {
        let main = code_files(m, "main");
        if main < MIN_FILES_FOR_TESTS || is_test_support_module(m) {
            continue;
        }
        let tests = m
            .source_sets
            .iter()
            .filter(|(n, _)| n.starts_with("test") || n.starts_with("androidTest"))
            .map(|(_, s)| s.code_file_count())
            .sum::<usize>();
        if tests == 0 {
            untested.push((m, main));
        }
    }
    let Some((first, _)) = untested.first() else {
        return Vec::new();
    };
    let list: Vec<String> = untested
        .iter()
        .map(|(m, n)| format!("{} ({n})", m.display_name()))
        .collect();
    let msg = if untested.len() == 1 {
        format!("Modul {} nemá žádný test.", list[0])
    } else {
        format!(
            "Android moduly bez testů ({}): {}.",
            untested.len(),
            list.join(", ")
        )
    };
    let mut f = meta
        .finding(msg)
        .fix("Přidej unit testy do src/test (JUnit) a pro UI instrumentované testy do src/androidTest. V závorce je počet souborů s kódem.");
    if let Some(b) = &first.build_file {
        f = f.at(b.clone(), None);
    }
    vec![f]
}

fn ios_without_test_target(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for app in &p.ios_apps {
        let Some(x) = &app.pbxproj else { continue };
        if x.has_test_target() {
            continue;
        }
        let mut f = meta
            .finding(format!(
                "{} nemá žádný testovací target.",
                app.name().unwrap_or_else(|| "iOS aplikace".into())
            ))
            .fix("V Xcode přidej File > New > Target > Unit Testing Bundle a zařaď ho do sdíleného schématu aplikace.");
        if let Some(path) = &app.pbxproj_path {
            f = f.at(path.clone(), None);
        }
        out.push(f);
    }
    out
}
