//! Jádro Vitals: model KMP, Android nebo iOS projektu, pravidla a skóre zdraví.
//!
//! CLI i budoucí GUI nad tímto crate jen zobrazují výsledky.

pub mod config;
pub mod finding;
pub mod fix;
pub mod gradle;
pub mod project;
pub mod report;
pub mod rules;
pub mod ui;
pub mod version;
pub mod xcode;

pub use config::Config;
pub use finding::{Area, Finding, Location, Severity};
pub use project::{Module, ModuleKind, Project, ProjectKind};
pub use report::Report;
pub use rules::{all_rules, Rule, RuleMeta};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
