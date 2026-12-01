//! Oblast `android`: Android aplikace a knihovny (SDK verze, manifest, release build).
//!
//! Platí pro čistý Android i pro Android část KMP projektu. Pravidla čtou jen build
//! skripty, `gradle.properties` a `AndroidManifest.xml`.

use std::path::PathBuf;
use std::sync::LazyLock;

use regex::Regex;

use super::{FnRule, Rule, RuleMeta, RuleScope};
use crate::finding::{Area, Finding, Severity};
use crate::project::{Module, Project};

const fn meta(
    id: &'static str,
    severity: Severity,
    title: &'static str,
    why: &'static str,
    docs: Option<&'static str>,
) -> RuleMeta {
    RuleMeta {
        id,
        area: Area::Android,
        severity,
        title,
        why,
        docs,
        fast: true,
        scope: RuleScope::Android,
    }
}

/// Nejnižší `targetSdk`, který Google Play přijímá pro nové aplikace a aktualizace.
/// Google ho zvedá každý rok v srpnu.
pub const PLAY_MIN_TARGET_SDK: u32 = 35;
/// Pod tímhle `minSdk` už nejde použít současné AndroidX a Jetpack Compose.
pub const MIN_SDK_FLOOR: u32 = 21;

pub fn rules() -> Vec<Box<dyn Rule>> {
    let list: Vec<FnRule> = vec![
        FnRule {
            meta: meta(
                "AND-001",
                Severity::Error,
                "targetSdk pod požadavkem Google Play",
                "Google Play nepřijme novou aplikaci ani aktualizaci s targetSdk pod aktuálním minimem. Bez targetSdk se použije minSdk a aplikace běží v režimu kompatibility se starým Androidem.",
                Some("https://developer.android.com/google/play/requirements/target-sdk"),
            ),
            check: target_sdk,
        },
        FnRule {
            meta: meta(
                "AND-002",
                Severity::Error,
                "compileSdk je nižší než targetSdk",
                "Aplikace by cílila na verzi Androidu, proti které se vůbec nekompiluje. AGP to hlásí a nové API nejsou k dispozici.",
                Some("https://developer.android.com/build/configure-app-module"),
            ),
            check: compile_below_target,
        },
        FnRule {
            meta: meta(
                "AND-003",
                Severity::Warning,
                "Příliš nízký minSdk",
                "Současné AndroidX knihovny a Jetpack Compose vyžadují minSdk 21 a víc (nové verze často 23). S nižší hodnotou build spadne na manifest merger.",
                Some("https://developer.android.com/jetpack/androidx/versions"),
            ),
            check: min_sdk,
        },
        FnRule {
            meta: meta(
                "AND-004",
                Severity::Warning,
                "kapt místo KSP",
                "kapt generuje Java stuby a s Kotlinem 2 (K2) běží v režimu kompatibility. KSP je výrazně rychlejší a podporuje ho Room, Hilt, Moshi i další.",
                Some("https://developer.android.com/build/migrate-to-ksp"),
            ),
            check: kapt,
        },
        FnRule {
            meta: meta(
                "AND-005",
                Severity::Info,
                "Release build bez R8 (minifikace)",
                "Bez isMinifyEnabled je release APK/AAB větší, pomalejší a kód není obfuskovaný.",
                Some("https://developer.android.com/build/shrink-code"),
            ),
            check: release_minify,
        },
        FnRule {
            meta: meta(
                "AND-006",
                Severity::Error,
                "Chybí namespace (package v manifestu)",
                "Od AGP 8 se balíček pro R a BuildConfig bere jen z `namespace` v build skriptu. Atribut package v AndroidManifest.xml se ignoruje a build skončí chybou.",
                Some("https://developer.android.com/build/configure-app-module#set-namespace"),
            ),
            check: namespace,
        },
        FnRule {
            meta: meta(
                "AND-007",
                Severity::Warning,
                "Zastaralá Android vlastnost v gradle.properties",
                "Některé vlastnosti AGP zpomalují build nebo je AGP 8/9 už nepodporuje.",
                Some("https://developer.android.com/build/releases/gradle-plugin"),
            ),
            check: android_properties,
        },
        FnRule {
            meta: meta(
                "AND-008",
                Severity::Warning,
                "Rizikové nastavení v AndroidManifest.xml",
                "Nešifrovaný HTTP provoz a natvrdo zapnuté ladění jsou bezpečnostní riziko a Google Play debuggable build odmítne.",
                Some("https://developer.android.com/privacy-and-security/security-tips"),
            ),
            check: manifest_risks,
        },
        FnRule {
            meta: meta(
                "AND-009",
                Severity::Error,
                "Komponenta s intent-filter nemá android:exported",
                "Od targetSdk 31 musí každá activity, service a receiver s <intent-filter> uvést android:exported, jinak se aplikace nenainstaluje.",
                Some("https://developer.android.com/about/versions/12/behavior-changes-12#exported"),
            ),
            check: missing_exported,
        },
        FnRule {
            meta: meta(
                "AND-010",
                Severity::Error,
                "Heslo k podpisovému klíči v build skriptu",
                "Heslo zapsané v build skriptu je v gitu a vidí ho každý, kdo má přístup k repozitáři.",
                Some("https://developer.android.com/studio/publish/app-signing#secure-shared-keystore"),
            ),
            check: signing_passwords,
        },
    ];
    list.into_iter()
        .map(|r| Box::new(r) as Box<dyn Rule>)
        .collect()
}

/// Moduly s Android částí a jejich build skript.
fn android_modules(p: &Project) -> impl Iterator<Item = (&Module, &PathBuf)> {
    p.modules
        .iter()
        .filter(|m| m.has_android_part() && m.script.is_some())
        .filter_map(|m| m.build_file.as_ref().map(|b| (m, b)))
}

fn catalog(p: &Project) -> Option<&crate::gradle::VersionCatalog> {
    p.catalog.as_ref().map(|c| &c.value)
}

const TARGET_SDK: &[&str] = &["targetSdk", "targetSdkVersion"];
const COMPILE_SDK: &[&str] = &["compileSdk", "compileSdkVersion"];
const MIN_SDK: &[&str] = &["minSdk", "minSdkVersion"];

fn target_sdk(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for (m, b) in android_modules(p).filter(|(m, _)| m.is_android_app()) {
        match m.android_int(TARGET_SDK, catalog(p)) {
            Some((v, line)) if v < PLAY_MIN_TARGET_SDK => out.push(
                meta.finding(format!(
                    "{} má targetSdk {v}, Google Play vyžaduje aspoň {PLAY_MIN_TARGET_SDK}.",
                    m.display_name()
                ))
                .fix(format!(
                    "Zvyš targetSdk (a compileSdk) aspoň na {PLAY_MIN_TARGET_SDK} a projdi změny chování nových verzí Androidu."
                ))
                .at(b.clone(), Some(line)),
            ),
            Some(_) => {}
            None => {
                // SDK verze může nastavovat convention plugin. Hlásí se jen tehdy, když
                // modul nastavuje compileSdk sám a targetSdk vynechal.
                if m.android_int(COMPILE_SDK, catalog(p)).is_some() {
                    out.push(
                        meta.finding(format!(
                            "{} nenastavuje targetSdk, použije se minSdk.",
                            m.display_name()
                        ))
                        .severity(Severity::Warning)
                        .fix(format!(
                            "Do `defaultConfig {{ }}` přidej `targetSdk = {PLAY_MIN_TARGET_SDK}` (nebo novější)."
                        ))
                        .at(b.clone(), None),
                    );
                }
            }
        }
    }
    out
}

fn compile_below_target(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for (m, b) in android_modules(p) {
        let (Some((c, line)), Some((t, _))) = (
            m.android_int(COMPILE_SDK, catalog(p)),
            m.android_int(TARGET_SDK, catalog(p)),
        ) else {
            continue;
        };
        if c < t {
            out.push(
                meta.finding(format!(
                    "{} má compileSdk {c}, ale targetSdk {t}.",
                    m.display_name()
                ))
                .fix(format!("Nastav compileSdk aspoň na {t}."))
                .at(b.clone(), Some(line)),
            );
        }
    }
    out
}

fn min_sdk(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for (m, b) in android_modules(p) {
        if let Some((v, line)) = m.android_int(MIN_SDK, catalog(p)) {
            if v < MIN_SDK_FLOOR {
                out.push(
                    meta.finding(format!("{} má minSdk {v}.", m.display_name()))
                        .fix(format!(
                            "Zvyš minSdk aspoň na {MIN_SDK_FLOOR} (doporučeně 23 nebo víc)."
                        ))
                        .at(b.clone(), Some(line)),
                );
            }
        }
    }
    out
}

const KAPT_PLUGINS: &[&str] = &["org.jetbrains.kotlin.kapt", "kotlin-kapt", "kapt"];

fn kapt(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for m in &p.modules {
        let (Some(s), Some(b)) = (&m.script, &m.build_file) else {
            continue;
        };
        let plugin_line = s
            .plugins
            .iter()
            .find(|pl| {
                pl.applied
                    && pl
                        .id
                        .as_deref()
                        .is_some_and(|id| KAPT_PLUGINS.contains(&id))
            })
            .map(|pl| pl.line);
        let kapt_deps: Vec<_> = s
            .dependencies
            .iter()
            .filter(|d| d.configuration == "kapt")
            .collect();
        let line = plugin_line.or(kapt_deps.first().map(|d| d.line));
        if line.is_none()
            && !m
                .plugin_ids
                .iter()
                .any(|id| KAPT_PLUGINS.contains(&id.as_str()))
        {
            continue;
        }
        let what = if kapt_deps.is_empty() {
            String::from("používá kapt")
        } else {
            format!("používá kapt ({} závislostí)", kapt_deps.len())
        };
        out.push(
            meta.finding(format!("{} {what}.", m.display_name()))
                .fix("Přidej plugin com.google.devtools.ksp, závislosti `kapt(...)` přepiš na `ksp(...)` a plugin kapt odeber. Knihovna bez KSP podpory (třeba Data Binding) musí kapt zatím nechat.")
                .at(b.clone(), line),
        );
    }
    out
}

static MINIFY_TRUE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:isMinifyEnabled|minifyEnabled)\s*(?:=\s*)?(?:\(\s*)?true\b").unwrap()
});
static MINIFY_FALSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:isMinifyEnabled|minifyEnabled)\s*(?:=\s*)?(?:\(\s*)?false\b").unwrap()
});

static MINIFY_ANY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:isMinifyEnabled|minifyEnabled)\b").unwrap());

fn release_minify(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for (m, b) in android_modules(p).filter(|(m, _)| m.is_android_app()) {
        let s = m.script.as_ref().unwrap();
        if MINIFY_TRUE.is_match(&s.code) {
            continue;
        }
        let explicit_false = MINIFY_FALSE
            .find_iter(&s.code)
            .find(|mm| {
                s.is_inside(mm.start(), "release")
                    || s.is_inside(mm.start(), "getByName(\"release\")")
            })
            .map(|mm| s.line_at(mm.start()));
        // Bez explicitního `false` se hlásí jen modul s AGP pluginem přímo v build skriptu.
        // Convention plugin nebo výraz (`providers.gradleProperty(...)`) minifikaci nastavit může.
        if explicit_false.is_none()
            && (!m.has_plugin(crate::project::ANDROID_APP_PLUGIN)
                || !s.has_block("android")
                || MINIFY_ANY.is_match(&s.code))
        {
            continue;
        }
        out.push(
            meta.finding(format!(
                "{} staví release bez R8 (isMinifyEnabled).",
                m.display_name()
            ))
            .fix("V `buildTypes { release { } }` nastav `isMinifyEnabled = true` a `isShrinkResources = true` a doplň proguard-rules.pro pro knihovny, které to potřebují.")
            .at(b.clone(), explicit_false),
        );
    }
    out
}

static MANIFEST_PACKAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<manifest\b[^>]*\bpackage\s*=\s*"([^"]+)""#).unwrap());

fn namespace(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    if p.agp_version().is_some_and(|v| !v.at_least("8.0")) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (m, b) in android_modules(p) {
        if m.namespace().is_some() {
            continue;
        }
        for manifest in m.android_manifests(&p.root) {
            let Some(text) = p.read_to_string(&manifest) else {
                continue;
            };
            let text = strip_xml_comments(&text);
            if let Some(c) = MANIFEST_PACKAGE.captures(&text) {
                out.push(
                    meta.finding(format!(
                        "{} nemá namespace, balíček `{}` je jen v manifestu.",
                        m.display_name(),
                        &c[1]
                    ))
                    .fix(format!(
                        "Do `android {{ }}` v {} přidej `namespace = \"{}\"` a atribut package z manifestu smaž.",
                        b.display(),
                        &c[1]
                    ))
                    .at(manifest.clone(), Some(line_of(&text, c.get(0).unwrap().start()))),
                );
            }
        }
    }
    out
}

fn android_properties(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let Some(props) = &p.gradle_properties else {
        return Vec::new();
    };
    let v = &props.value;
    let mut out = Vec::new();
    let mut push = |key: &str, sev: Severity, msg: String, fix: &str| {
        out.push(
            meta.finding(msg)
                .severity(sev)
                .fix(fix)
                .at(props.path.clone(), v.line_of(key)),
        );
    };
    // android.enableJetifier hlásí BUILD-017.
    if v.get_bool("android.useAndroidX") == Some(false) {
        push(
            "android.useAndroidX",
            Severity::Warning,
            "android.useAndroidX=false, projekt používá staré support knihovny.".into(),
            "Přejdi na AndroidX (Android Studio: Refactor > Migrate to AndroidX).",
        );
    }
    if v.get_bool("android.nonTransitiveRClass") == Some(false) {
        push(
            "android.nonTransitiveRClass",
            Severity::Info,
            "android.nonTransitiveRClass=false zvětšuje R třídy a zpomaluje build.".into(),
            "Vlastnost smaž (od AGP 8 je výchozí true) a odkazy na cizí resources piš s plným balíčkem.",
        );
    }
    for key in [
        "android.defaults.buildfeatures.buildconfig",
        "android.defaults.buildfeatures.aidl",
        "android.defaults.buildfeatures.renderscript",
        "android.enableR8.fullMode",
    ] {
        if v.get(key).is_some() {
            push(
                key,
                Severity::Warning,
                format!("Vlastnost {key} je v AGP deprecated."),
                "Smaž ji a funkci zapni přímo v modulu, který ji potřebuje (např. `buildFeatures { buildConfig = true }`).",
            );
        }
    }
    out
}

fn strip_xml_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        let end = after.find("-->").map(|e| e + 3).unwrap_or(after.len());
        // Komentář nahradí mezerami, aby offsety a řádky seděly.
        out.extend(
            after[..end]
                .chars()
                .map(|c| if c == '\n' { '\n' } else { ' ' }),
        );
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

fn line_of(text: &str, offset: usize) -> u32 {
    text[..offset.min(text.len())].matches('\n').count() as u32 + 1
}

/// Všechny manifesty Android modulů.
fn manifests(p: &Project) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    for (m, _) in android_modules(p) {
        for path in m.android_manifests(&p.root) {
            if let Some(text) = p.read_to_string(&path) {
                out.push((path, strip_xml_comments(&text)));
            }
        }
    }
    out
}

fn attr_true(tag: &str, attr: &str) -> bool {
    Regex::new(&format!(r#"\b{}\s*=\s*"true""#, regex::escape(attr)))
        .unwrap()
        .is_match(tag)
}

static APPLICATION_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<application\b[^>]*>").unwrap());

fn manifest_risks(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for (path, text) in manifests(p) {
        let Some(app) = APPLICATION_TAG.find(&text) else {
            continue;
        };
        let tag = app.as_str();
        let line = Some(line_of(&text, app.start()));
        if attr_true(tag, "android:debuggable") {
            out.push(
                meta.finding("Manifest natvrdo zapíná android:debuggable.")
                    .severity(Severity::Error)
                    .fix("Atribut smaž. Debug build je laditelný sám, release laditelný být nesmí.")
                    .at(path.clone(), line),
            );
        }
        if attr_true(tag, "android:usesCleartextTraffic") {
            out.push(
                meta.finding("Manifest povoluje nešifrovaný HTTP provoz (usesCleartextTraffic).")
                    .fix("Atribut smaž, nebo HTTP povol jen pro konkrétní domény přes networkSecurityConfig (třeba jen v debug source setu).")
                    .at(path.clone(), line),
            );
        }
    }
    out
}

static ANDROID_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"android:name\s*=\s*"([^"]+)""#).unwrap());
static COMPONENT_OPEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<(activity-alias|activity|service|receiver)\b[^>]*>").unwrap());

fn missing_exported(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for (path, text) in manifests(p) {
        for c in COMPONENT_OPEN.captures_iter(&text) {
            let open = c.get(0).unwrap();
            let tag = open.as_str();
            if tag.ends_with("/>") || tag.contains("android:exported") {
                continue;
            }
            let close = format!("</{}>", &c[1]);
            let body_end = text[open.end()..]
                .find(&close)
                .map(|e| open.end() + e)
                .unwrap_or(text.len());
            if !text[open.end()..body_end].contains("<intent-filter") {
                continue;
            }
            let name = ANDROID_NAME
                .captures(tag)
                .map(|n| n[1].to_string())
                .unwrap_or_else(|| c[1].to_string());
            out.push(
                meta.finding(format!("{} {name} má <intent-filter>, ale ne android:exported.", &c[1]))
                    .fix("Doplň `android:exported=\"true\"` (launcher activity, deep linky), jinak `\"false\"`.")
                    .at(path.clone(), Some(line_of(&text, open.start()))),
            );
        }
    }
    out
}

static SIGNING_PASSWORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\b(storePassword|keyPassword)\s*(?:=\s*|\(\s*|\s+)["']([^"']*)["']"#).unwrap()
});

fn signing_passwords(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for (m, b) in android_modules(p) {
        let s = m.script.as_ref().unwrap();
        for c in SIGNING_PASSWORD.captures_iter(&s.code) {
            // `"${System.getenv(...)}"` a podobné šablony heslo neobsahují.
            if c[2].is_empty() || c[2].contains('$') {
                continue;
            }
            out.push(
                meta.finding(format!("{} má {} zapsané přímo v build skriptu.", m.display_name(), &c[1]))
                    .fix("Heslo načti z proměnné prostředí nebo z ~/.gradle/gradle.properties (`providers.gradleProperty(\"...\")`) a v gitu ho změň, protože už uniklo.")
                    .at(b.clone(), Some(s.line_at(c.get(0).unwrap().start()))),
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_comments_keeping_lines() {
        let t = "a\n<!-- x\ny -->\n<b/>";
        let s = strip_xml_comments(t);
        assert_eq!(s.lines().count(), t.lines().count());
        assert!(!s.contains("x"));
        assert_eq!(line_of(&s, s.find("<b").unwrap()), 4);
    }
}
