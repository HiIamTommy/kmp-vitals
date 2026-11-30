//! Report: spuštění pravidel, skóre zdraví a serializace do JSON.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::config::Config;
use crate::finding::{Area, Finding, Severity};
use crate::project::{ModuleKind, Project, ProjectKind};
use crate::rules::Rule;
use crate::ui::SharedUi;
use crate::xcode::{self, DependencyManager};

/// Kterou podmnožinu pravidel spustit.
#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    /// Prázdné = všechny oblasti.
    pub areas: Vec<Area>,
    /// Jen rychlá pravidla (kontrola před buildem).
    pub fast_only: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub vitals_version: &'static str,
    pub project: ProjectSummary,
    /// Celkové skóre 0–100 (průměr oblastí, které běžely).
    pub score: u8,
    pub areas: Vec<AreaSummary>,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectSummary {
    pub root: String,
    pub name: Option<String>,
    pub kind: ProjectKind,
    pub kotlin: Option<String>,
    pub gradle: Option<String>,
    pub agp: Option<String>,
    pub compose_multiplatform: Option<String>,
    /// Nejnižší `IPHONEOS_DEPLOYMENT_TARGET` iOS aplikací.
    pub ios_deployment_target: Option<String>,
    /// Nejnižší `SWIFT_VERSION` iOS aplikací.
    pub swift: Option<String>,
    /// Správci závislostí iOS aplikací (`spm`, `cocoa-pods`, `carthage`).
    pub ios_dependencies: Vec<DependencyManager>,
    pub shared_ui: SharedUi,
    pub modules: Vec<ModuleSummary>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleSummary {
    pub path: String,
    pub kind: ModuleKind,
    pub targets: Vec<String>,
    /// Source set → počet souborů s kódem.
    pub source_sets: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AreaSummary {
    pub area: Area,
    pub score: u8,
    pub errors: usize,
    pub warnings: usize,
    pub infos: usize,
}

/// Body, které nález dané závažnosti strhne ze skóre oblasti.
fn penalty(s: Severity) -> u32 {
    match s {
        Severity::Error => 25,
        Severity::Warning => 8,
        Severity::Info => 2,
    }
}

impl Report {
    pub fn run(
        project: &Project,
        rules: &[Box<dyn Rule>],
        config: &Config,
        opts: &RunOptions,
    ) -> Report {
        let selected: Vec<&Box<dyn Rule>> = rules
            .iter()
            .filter(|r| opts.areas.is_empty() || opts.areas.contains(&r.meta().area))
            .filter(|r| !opts.fast_only || r.meta().fast)
            .filter(|r| r.meta().applies_to(project))
            .filter(|r| !config.is_disabled(r.meta().id))
            .collect();

        let mut ran_areas: Vec<Area> = selected.iter().map(|r| r.meta().area).collect();
        ran_areas.sort();
        ran_areas.dedup();

        let mut findings: Vec<Finding> = selected.iter().flat_map(|r| r.check(project)).collect();
        findings = config.apply(findings);
        findings.sort_by(|a, b| {
            b.severity
                .cmp(&a.severity)
                .then(a.area.cmp(&b.area))
                .then(a.rule.cmp(&b.rule))
                .then(a.location.cmp(&b.location))
        });

        let areas: Vec<AreaSummary> = ran_areas
            .iter()
            .map(|area| {
                let of_area = findings.iter().filter(|f| f.area == *area);
                let count = |s| of_area.clone().filter(|f| f.severity == s).count();
                let lost: u32 = of_area.clone().map(|f| penalty(f.severity)).sum();
                AreaSummary {
                    area: *area,
                    score: 100u32.saturating_sub(lost) as u8,
                    errors: count(Severity::Error),
                    warnings: count(Severity::Warning),
                    infos: count(Severity::Info),
                }
            })
            .collect();
        let score = if areas.is_empty() {
            100
        } else {
            (areas.iter().map(|a| a.score as u32).sum::<u32>() / areas.len() as u32) as u8
        };

        Report {
            vitals_version: crate::VERSION,
            project: summarize(project),
            score,
            areas,
            findings,
        }
    }

    pub fn count(&self, severity: Severity) -> usize {
        self.findings
            .iter()
            .filter(|f| f.severity == severity)
            .count()
    }

    /// Má report nález aspoň dané závažnosti? (pro exit code v CI)
    pub fn has_at_least(&self, severity: Severity) -> bool {
        self.findings.iter().any(|f| f.severity >= severity)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("report jde vždy serializovat")
    }
}

fn summarize(p: &Project) -> ProjectSummary {
    ProjectSummary {
        root: p.root.display().to_string(),
        name: p.name(),
        kind: p.kind,
        kotlin: p.kotlin_version().map(|v| v.to_string()),
        gradle: p.gradle_version().map(|v| v.to_string()),
        agp: p.agp_version().map(|v| v.to_string()),
        compose_multiplatform: p.compose_mp_version().map(|v| v.to_string()),
        ios_deployment_target: xcode::min_version(
            p.ios_apps
                .iter()
                .filter_map(|a| a.pbxproj.as_ref())
                .flat_map(|x| x.setting_values("IPHONEOS_DEPLOYMENT_TARGET")),
        )
        .map(|v| v.to_string()),
        swift: xcode::min_version(
            p.ios_apps
                .iter()
                .filter_map(|a| a.pbxproj.as_ref())
                .flat_map(|x| x.setting_values("SWIFT_VERSION")),
        )
        .map(|v| v.to_string()),
        ios_dependencies: {
            let mut d: Vec<DependencyManager> = p
                .ios_apps
                .iter()
                .flat_map(|a| a.dependency_managers())
                .collect();
            d.sort();
            d.dedup();
            d
        },
        shared_ui: p.shared_ui.clone(),
        modules: p
            .modules
            .iter()
            .filter(|m| m.path != ":" || m.kind != ModuleKind::Other)
            .map(|m| ModuleSummary {
                path: m.path.clone(),
                kind: m.kind,
                targets: m
                    .script
                    .as_ref()
                    .map(|s| s.targets.iter().map(|t| t.name.clone()).collect())
                    .unwrap_or_default(),
                source_sets: m
                    .source_sets
                    .iter()
                    .map(|(n, s)| (n.clone(), s.code_file_count()))
                    .collect(),
            })
            .collect(),
    }
}
