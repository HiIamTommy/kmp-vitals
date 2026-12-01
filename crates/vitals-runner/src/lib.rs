//! Spouštění `./gradlew` (na Windows `gradlew.bat`) a zpracování jeho výstupu.
//!
//! Vitals Gradle nenahrazuje: Kotlin compiler, KMP plugin a AGP běží jen uvnitř Gradle.
//! Tady je jednodušší ovládání (`tasks`), čitelný výstup (`output`) a rady ke známým
//! chybám (`known`).

pub mod android;
pub mod cache;
pub mod ci;
pub mod clean;
pub mod daemons;
pub mod deps;
pub mod devices;
pub mod gradle;
pub mod ios;
pub mod known;
pub mod lint;
pub mod logs;
pub mod output;
pub mod profile;
pub mod tasks;
pub mod variants;

pub use gradle::{run_gradle, run_logged, RunError, RunOutcome, Stream};
pub use output::{BuildSummary, Diagnostic, DiagnosticSeverity, Event};
pub use tasks::{plan_build, plan_run, plan_test, GradlePlan, PlanError, RunTarget, TestTarget};
