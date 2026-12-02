//! Oblast `ui`: sdílené UI v Compose Multiplatform.
//!
//! Pravidla běží jen tehdy, když Vitals v projektu rozpozná Compose Multiplatform
//! (viz [`crate::ui::detect_shared_ui`]). Jinak se oblast přeskočí.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::{FnRule, Rule, RuleMeta, RuleScope};
use crate::finding::{Area, Finding, Severity};
use crate::gradle::DependencyNotation;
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
        area: Area::Ui,
        severity,
        title,
        why,
        docs,
        fast: true,
        scope: RuleScope::ComposeMp,
    }
}

pub fn rules() -> Vec<Box<dyn Rule>> {
    let list: Vec<FnRule> = vec![
        FnRule {
            meta: meta(
                "UI-001",
                Severity::Error,
                "Info.plist nemá CADisableMinimumFrameDurationOnPhone",
                "Compose Multiplatform na iOS kreslí až 120 Hz jen s klíčem CADisableMinimumFrameDurationOnPhone = true. Bez něj ComposeUIViewController při startu spadne (enforceStrictPlistSanityCheck), nebo UI běží jen na 60 Hz.",
                Some("https://www.jetbrains.com/help/kotlin-multiplatform-dev/compose-ios-ui-integration.html"),
            ),
            check: frame_duration_key,
        },
        FnRule {
            meta: meta(
                "UI-002",
                Severity::Error,
                "Android-only Compose API ve sdíleném UI",
                "LocalContext, R.* resources, androidx.activity nebo Hilt existují jen na Androidu. Sdílené UI se s nimi pro iOS nezkompiluje.",
                Some("https://www.jetbrains.com/help/kotlin-multiplatform-dev/compose-multiplatform-resources.html"),
            ),
            check: android_api_in_common_ui,
        },
        FnRule {
            meta: meta(
                "UI-003",
                Severity::Warning,
                "Chybějící překlady v composeResources",
                "Text bez překladu se v dané řeči zobrazí ve výchozím jazyce. Uživatel pak vidí aplikaci napůl přeloženou.",
                Some("https://www.jetbrains.com/help/kotlin-multiplatform-dev/compose-localize-strings.html"),
            ),
            check: missing_translations,
        },
        FnRule {
            meta: meta(
                "UI-004",
                Severity::Warning,
                "composeResources bez knihovny components-resources",
                "Třída Res a funkce stringResource/painterResource vzniknou jen se závislostí compose.components.resources ve commonMain.",
                Some("https://www.jetbrains.com/help/kotlin-multiplatform-dev/compose-multiplatform-resources-setup.html"),
            ),
            check: resources_dependency,
        },
    ];
    list.into_iter()
        .map(|r| Box::new(r) as Box<dyn Rule>)
        .collect()
}

static COMPOSE_VC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bComposeUIViewController\s*[({]").unwrap());
static FRAME_KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<key>\s*CADisableMinimumFrameDurationOnPhone\s*</key>\s*<true\s*/>").unwrap()
});

/// Volá některý iOS source set `ComposeUIViewController`?
fn compose_on_ios(p: &Project) -> bool {
    p.multiplatform_modules().any(|m| {
        m.source_sets
            .iter()
            .filter(|(n, _)| n.starts_with("ios") || n.starts_with("apple"))
            .flat_map(|(_, s)| &s.kotlin_files)
            .any(|f| p.read_to_string(f).is_some_and(|t| COMPOSE_VC.is_match(&t)))
    })
}

fn frame_duration_key(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    if !compose_on_ios(p) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for app in &p.ios_apps {
        // Build setting INFOPLIST_KEY_CADisableMinimumFrameDurationOnPhone nepomůže: Xcode do
        // vygenerovaného Info.plist zapíše jen klíče ze svého seznamu a tenhle mezi nimi není
        // (ověřeno e2e testem, aplikace s ním na simulátoru spadla).
        let only_setting = app.pbxproj.as_ref().is_some_and(|x| {
            x.setting_values("INFOPLIST_KEY_CADisableMinimumFrameDurationOnPhone")
                .next()
                .is_some()
        });
        let plists: Vec<&PathBuf> = app
            .info_plists
            .iter()
            .filter(|p| !p.to_string_lossy().contains("Tests"))
            .collect();
        let in_plist = plists
            .iter()
            .any(|f| p.read_to_string(f).is_some_and(|t| FRAME_KEY.is_match(&t)));
        if in_plist {
            continue;
        }
        // Xcode projekt generovaný z XcodeGen/Tuist (necommitnutý .xcodeproj): klíč hledej
        // ve specifikaci. Bez projektu, plistu i specifikace se nedá nic ověřit.
        let spec = ["project.yml", "project.yaml", "Project.swift"]
            .iter()
            .map(|n| app.dir.join(n))
            .find(|f| p.root.join(f).is_file());
        if app.pbxproj.is_none() && plists.is_empty() {
            match &spec {
                Some(f)
                    if p.read_to_string(f).is_some_and(|t| {
                        // INFOPLIST_KEY_… nestačí, klíč musí být ve vlastnostech Info.plist.
                        t.replace("INFOPLIST_KEY_CADisableMinimumFrameDurationOnPhone", "")
                            .contains("CADisableMinimumFrameDurationOnPhone")
                    }) =>
                {
                    continue
                }
                Some(_) => {}
                None => continue,
            }
        }
        let mut f = if only_setting {
            meta.finding("Compose UI běží na iOS a CADisableMinimumFrameDurationOnPhone je jen v build setting INFOPLIST_KEY_…, které Xcode do Info.plist nezapíše.")
                .fix("Přidej klíč do Info.plist: v Xcode Target → Info → Custom iOS Target Properties `CADisableMinimumFrameDurationOnPhone` (Boolean) = YES, build setting můžeš smazat.")
        } else {
            meta.finding("Compose UI běží na iOS, ale Info.plist nemá CADisableMinimumFrameDurationOnPhone = true.")
                .fix("Do Info.plist aplikace přidej `<key>CADisableMinimumFrameDurationOnPhone</key><true/>`, nebo v Xcode Target → Info → Custom iOS Target Properties.")
        };
        if let Some(first) = plists.first() {
            f = f.at((*first).clone(), None);
        } else if let Some(pbx) = &app.pbxproj_path {
            f = f.at(pbx.clone(), None);
        } else if let Some(spec) = &spec {
            f = f.at(spec.clone(), None);
        }
        out.push(f);
    }
    out
}

/// Android-only API, které ve sdíleném UI nepřeloží: (regex, popis, rada).
static ANDROID_UI_API: LazyLock<Vec<(Regex, &'static str, &'static str)>> = LazyLock::new(|| {
    vec![
        (
            Regex::new(r"(?m)^\s*import\s+androidx\.compose\.ui\.platform\.LocalContext\b").unwrap(),
            "LocalContext",
            "Context předej přes expect/actual nebo DI jen v androidMain. Ve sdíleném UI ho nepotřebuješ pro resources (Res.*).",
        ),
        (
            Regex::new(r"\bR\.(?:string|drawable|color|dimen|font|raw|mipmap|plurals|array)\.\w+").unwrap(),
            "Android resources R.*",
            "Přesuň resources do src/commonMain/composeResources a použij Res.string.x / Res.drawable.x se stringResource()/painterResource().",
        ),
        (
            Regex::new(r"(?m)^\s*import\s+androidx\.activity\.").unwrap(),
            "androidx.activity",
            "BackHandler a další API z androidx.activity používej jen v androidMain. Pro zpět je v Compose Multiplatform BackHandler z org.jetbrains.compose.ui (nebo navigace).",
        ),
        (
            Regex::new(r"(?m)^\s*import\s+androidx\.hilt\.|\bhiltViewModel\s*\(").unwrap(),
            "Hilt",
            "Ve sdíleném UI použij koinViewModel() (Koin) nebo viewModel { } z lifecycle-viewmodel-compose pro KMP.",
        ),
    ]
});

fn android_api_in_common_ui(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for m in p.multiplatform_modules() {
        for (name, set) in &m.source_sets {
            if !name.starts_with("common") {
                continue;
            }
            for file in &set.kotlin_files {
                let Some(text) = p.read_to_string(file) else {
                    continue;
                };
                for (re, label, fix) in ANDROID_UI_API.iter() {
                    if let Some(mm) = re.find(&text) {
                        let line = text[..mm.start()].matches('\n').count() as u32 + 1;
                        out.push(
                            meta.finding(format!("{name} používá {label}."))
                                .fix(*fix)
                                .at(file.clone(), Some(line)),
                        );
                    }
                }
            }
        }
    }
    out
}

static RES_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<(string|plurals|string-array)\b([^>]*)\bname\s*=\s*"([^"]+)"([^>]*)>"#).unwrap()
});

/// Názvy textů ze všech XML ve složce (`values`, `values-cs`).
fn string_names(dir: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return out;
    };
    for e in rd.flatten() {
        let path = e.path();
        if path.extension().is_none_or(|x| x != "xml") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        for c in RES_NAME.captures_iter(&text) {
            let attrs = format!("{}{}", &c[2], &c[4]);
            if attrs.contains("translatable=\"false\"") {
                continue;
            }
            out.insert(c[3].to_string());
        }
    }
    out
}

fn missing_translations(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for m in p.multiplatform_modules() {
        for set in m.source_sets.values().filter(|s| s.has_compose_resources) {
            let res = set.dir.join("composeResources");
            let base = string_names(&p.abs(&res.join("values")));
            if base.is_empty() {
                continue;
            }
            let mut locales: BTreeMap<String, PathBuf> = BTreeMap::new();
            if let Ok(rd) = fs::read_dir(p.abs(&res)) {
                for e in rd.flatten() {
                    let n = e.file_name().to_string_lossy().into_owned();
                    // `values-cs`, `values-pt-rBR`; kvalifikátory motivu (`values-dark`) a
                    // hustoty se nepřekládají.
                    if let Some(q) = n.strip_prefix("values-") {
                        if is_locale_qualifier(q) {
                            locales.insert(q.to_string(), res.join(&n));
                        }
                    }
                }
            }
            for (locale, dir) in locales {
                let have = string_names(&p.abs(&dir));
                let missing: Vec<&String> = base.difference(&have).collect();
                if missing.is_empty() {
                    continue;
                }
                let sample: Vec<&str> = missing.iter().take(5).map(|s| s.as_str()).collect();
                let more = if missing.len() > sample.len() {
                    format!(" a další ({} celkem)", missing.len())
                } else {
                    String::new()
                };
                let file = dir.join("strings.xml");
                let at = if p.abs(&file).is_file() {
                    file
                } else {
                    dir.clone()
                };
                out.push(
                    meta.finding(format!(
                        "{}: překlad `{locale}` nemá {}{more}.",
                        m.display_name(),
                        sample.join(", ")
                    ))
                    .fix(format!("Doplň chybějící texty do {}.", dir.display()))
                    .at(at, None),
                );
            }
        }
    }
    out
}

fn is_locale_qualifier(q: &str) -> bool {
    let first = q.split('-').next().unwrap_or("");
    (first.len() == 2 || first.len() == 3)
        && first.chars().all(|c| c.is_ascii_lowercase())
        && !matches!(first, "dpi" | "land" | "port" | "night")
}

fn has_resources_dependency(p: &Project, m: &Module) -> bool {
    let catalog = p.catalog.as_ref().map(|c| &c.value);
    m.script.as_ref().is_some_and(|s| {
        s.dependencies.iter().any(|d| match &d.notation {
            DependencyNotation::Compose { accessor } => accessor.contains("resources"),
            DependencyNotation::Catalog { accessor } => catalog
                .and_then(|c| c.library_by_accessor(accessor))
                .is_some_and(|(_, l)| l.name == "components-resources"),
            DependencyNotation::Coordinates { name, .. } => name == "components-resources",
            _ => false,
        })
    })
}

fn resources_dependency(meta: &RuleMeta, p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for m in p.multiplatform_modules() {
        if !m.source_sets.values().any(|s| s.has_compose_resources)
            || has_resources_dependency(p, m)
        {
            continue;
        }
        let mut f = meta
            .finding(format!(
                "{} má složku composeResources, ale ne závislost compose.components.resources.",
                m.display_name()
            ))
            .fix("Do `commonMain.dependencies { }` přidej `implementation(compose.components.resources)`.");
        if let Some(b) = &m.build_file {
            f = f.at(b.clone(), None);
        }
        out.push(f);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_qualifiers() {
        assert!(is_locale_qualifier("cs"));
        assert!(is_locale_qualifier("pt-rBR"));
        assert!(is_locale_qualifier("fil"));
        assert!(!is_locale_qualifier("dark"));
        assert!(!is_locale_qualifier("night"));
        assert!(!is_locale_qualifier("xxhdpi"));
    }

    #[test]
    fn android_ui_patterns() {
        let r = &ANDROID_UI_API[1].0;
        assert!(r.is_match("Text(stringResource(R.string.title))"));
        assert!(!r.is_match("Text(stringResource(Res.string.title))"));
    }
}
