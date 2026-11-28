//! Detekce sdíleného UI (Compose Multiplatform).

use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use crate::gradle::DependencyNotation;
use crate::project::{Project, COMPOSE_COMPILER_PLUGIN, COMPOSE_MP_PLUGIN};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SharedUiMode {
    /// Projekt sdílené UI nepoužívá, oblast `ui` se přeskočí.
    #[default]
    None,
    /// Compose Multiplatform je ve sdíleném kódu, ale iOS má i vlastní SwiftUI/UIKit obrazovky
    /// (nebo Compose zatím na iOS vůbec nevolá).
    Partial,
    /// UI je ve sdíleném kódu a iOS aplikace je jen tenký obal.
    Full,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SharedUi {
    pub mode: SharedUiMode,
    /// Co k výsledku vedlo (čitelné věty pro report).
    pub signals: Vec<String>,
}

static COMPOSE_VC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bComposeUIViewController\s*[({]").unwrap());
static SWIFTUI_VIEW: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bstruct\s+\w+\s*:\s*(?:[\w.]+\s*,\s*)*View\b").unwrap());

/// Swift views, které jen obalují Compose (`ContentView`, `ComposeView`), se nepočítají.
const WRAPPER_VIEWS: usize = 2;

pub fn detect_shared_ui(project: &Project) -> SharedUi {
    let mut signals = Vec::new();
    let mut compose_in_common = false;

    for m in project.multiplatform_modules() {
        if m.has_plugin(COMPOSE_MP_PLUGIN) {
            signals.push(format!("{}: plugin {COMPOSE_MP_PLUGIN}", m.display_name()));
            compose_in_common = true;
        } else if m.has_plugin(COMPOSE_COMPILER_PLUGIN) {
            signals.push(format!(
                "{}: plugin {COMPOSE_COMPILER_PLUGIN}",
                m.display_name()
            ));
        }
        if let Some(script) = &m.script {
            let catalog = project.catalog.as_ref().map(|c| &c.value);
            let has_compose_dep = script.dependencies.iter().any(|d| {
                d.source_set.as_deref() == Some("commonMain")
                    && match &d.notation {
                        DependencyNotation::Compose { .. } => true,
                        DependencyNotation::Catalog { accessor } => catalog
                            .and_then(|c| c.library_by_accessor(accessor))
                            .is_some_and(|(_, l)| l.group.starts_with("org.jetbrains.compose")),
                        DependencyNotation::Coordinates { group, .. } => {
                            group.starts_with("org.jetbrains.compose")
                        }
                        _ => false,
                    }
            });
            if has_compose_dep {
                signals.push(format!(
                    "{}: Compose závislosti v commonMain",
                    m.display_name()
                ));
                compose_in_common = true;
            }
        }
        if m.source_sets.values().any(|s| s.has_compose_resources) {
            signals.push(format!("{}: složka composeResources", m.display_name()));
        }
    }

    if !compose_in_common {
        return SharedUi {
            mode: SharedUiMode::None,
            signals,
        };
    }

    let mut has_ios_entry = false;
    for m in project.multiplatform_modules() {
        for (name, set) in &m.source_sets {
            if !name.starts_with("ios") && !name.starts_with("apple") {
                continue;
            }
            for f in &set.kotlin_files {
                if project
                    .read_to_string(f)
                    .is_some_and(|t| COMPOSE_VC.is_match(&t))
                {
                    signals.push(format!("ComposeUIViewController v {}", f.display()));
                    has_ios_entry = true;
                }
            }
        }
    }

    let swift_views: usize = project
        .ios_apps
        .iter()
        .flat_map(|a| &a.swift_files)
        .filter_map(|f| project.read_to_string(f))
        .map(|t| SWIFTUI_VIEW.find_iter(&t).count())
        .sum();
    if swift_views > 0 {
        signals.push(format!("SwiftUI views v iOS aplikaci: {swift_views}"));
    }

    let mode = if has_ios_entry && swift_views <= WRAPPER_VIEWS {
        SharedUiMode::Full
    } else {
        SharedUiMode::Partial
    };
    SharedUi { mode, signals }
}
