//! Překlad krátkých příkazů (`vitals run android`, `vitals test ios`) na Gradle tasky
//! podle modelu projektu.

use vitals_core::project::{ANDROID_APP_PLUGIN, COMPOSE_MP_PLUGIN};
use vitals_core::{Config, Module, ModuleKind, Project};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PlanError {
    #[error("projekt nemá žádný Android aplikační modul (plugin com.android.application)")]
    NoAndroidApp,
    #[error("modul {0} v projektu není")]
    UnknownModule(String),
    #[error("projekt má víc Android aplikací ({0}). Vyber jednu přes --module, nebo nastav [run] android-module ve vitals.toml.")]
    AmbiguousAndroidApp(String),
    #[error("projekt nemá žádný modul s testy pro {0}")]
    NoTests(String),
    #[error("{0}")]
    Unsupported(String),
}

/// Co spustit v Gradle a co udělat potom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GradlePlan {
    pub tasks: Vec<String>,
    /// Po úspěšném buildu spustit aplikaci na Android zařízení.
    pub launch_android: Option<String>,
    /// Popis pro výstup (`:composeApp:installDebug`).
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestTarget {
    /// Rychlé testy commonTest na JVM (jvmTest, jinak Android unit testy).
    Default,
    Android,
    Ios,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunTarget {
    Android,
    Desktop,
    Web,
}

fn targets(m: &Module) -> Vec<&str> {
    m.script
        .as_ref()
        .map(|s| s.targets.iter().map(|t| t.name.as_str()).collect())
        .unwrap_or_default()
}

fn target_kinds(m: &Module) -> Vec<&str> {
    m.script
        .as_ref()
        .map(|s| s.targets.iter().map(|t| t.kind.as_str()).collect())
        .unwrap_or_default()
}

fn task(module: &Module, name: &str) -> String {
    if module.path == ":" {
        format!(":{name}")
    } else {
        format!("{}:{name}", module.path)
    }
}

fn pick_module<'a>(
    project: &'a Project,
    explicit: Option<&str>,
    configured: Option<&str>,
    candidates: Vec<&'a Module>,
    none: PlanError,
) -> Result<&'a Module, PlanError> {
    if let Some(path) = explicit.or(configured) {
        let path = if path.starts_with(':') {
            path.to_string()
        } else {
            format!(":{path}")
        };
        return project.module(&path).ok_or(PlanError::UnknownModule(path));
    }
    match candidates.len() {
        0 => Err(none),
        1 => Ok(candidates[0]),
        _ => Err(PlanError::AmbiguousAndroidApp(
            candidates
                .iter()
                .map(|m| m.path.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        )),
    }
}

pub fn plan_run(
    project: &Project,
    config: &Config,
    target: RunTarget,
    module: Option<&str>,
    release: bool,
) -> Result<GradlePlan, PlanError> {
    match target {
        RunTarget::Android => {
            let apps: Vec<&Module> = project
                .modules
                .iter()
                .filter(|m| m.has_plugin(ANDROID_APP_PLUGIN))
                .collect();
            let m = pick_module(
                project,
                module,
                config.run.android_module.as_deref(),
                apps,
                PlanError::NoAndroidApp,
            )?;
            let variant = if release { "Release" } else { "Debug" };
            let install = task(m, &format!("install{variant}"));
            let app_id = m.application_id().or_else(|| m.namespace());
            Ok(GradlePlan {
                label: install.clone(),
                tasks: vec![install],
                launch_android: app_id,
            })
        }
        RunTarget::Desktop => {
            let candidates: Vec<&Module> = project
                .multiplatform_modules()
                .filter(|m| m.has_plugin(COMPOSE_MP_PLUGIN))
                .filter(|m| target_kinds(m).contains(&"jvm"))
                .collect();
            let m = pick_module(
                project,
                module,
                None,
                candidates,
                PlanError::Unsupported(
                    "projekt nemá desktop (JVM) target s Compose Multiplatform".into(),
                ),
            )?;
            let t = task(m, if release { "runRelease" } else { "run" });
            Ok(GradlePlan {
                label: t.clone(),
                tasks: vec![t],
                launch_android: None,
            })
        }
        RunTarget::Web => {
            let candidates: Vec<&Module> = project
                .multiplatform_modules()
                .filter(|m| {
                    let k = target_kinds(m);
                    k.contains(&"wasmJs") || k.contains(&"js")
                })
                .collect();
            let m = pick_module(
                project,
                module,
                None,
                candidates,
                PlanError::Unsupported("projekt nemá web target (wasmJs ani js)".into()),
            )?;
            let name = if target_kinds(m).contains(&"wasmJs") {
                "wasmJsBrowserDevelopmentRun"
            } else {
                "jsBrowserDevelopmentRun"
            };
            let t = task(m, name);
            Ok(GradlePlan {
                label: t.clone(),
                tasks: vec![t, "--continuous".into()],
                launch_android: None,
            })
        }
    }
}

/// Moduly, ve kterých se spouští testy.
fn test_modules<'a>(
    project: &'a Project,
    config: &Config,
    module: Option<&str>,
) -> Vec<&'a Module> {
    if let Some(path) = module.or(config.run.test_module.as_deref()) {
        let path = if path.starts_with(':') {
            path.to_string()
        } else {
            format!(":{path}")
        };
        return project.module(&path).into_iter().collect();
    }
    if project.is_multiplatform() {
        project.multiplatform_modules().collect()
    } else {
        // Čistý Android (nebo jiný Gradle projekt): unit testy Android a JVM modulů.
        project
            .modules
            .iter()
            .filter(|m| m.is_android() || m.kind == ModuleKind::Jvm)
            .collect()
    }
}

pub fn plan_test(
    project: &Project,
    config: &Config,
    target: TestTarget,
    module: Option<&str>,
) -> Result<GradlePlan, PlanError> {
    let modules = test_modules(project, config, module);
    if let (Some(path), true) = (module, modules.is_empty()) {
        return Err(PlanError::UnknownModule(path.to_string()));
    }
    let mut tasks = Vec::new();
    for m in &modules {
        let kinds = target_kinds(m);
        let names = targets(m);
        let has_android = kinds.contains(&"androidTarget") || kinds.contains(&"android");
        let chosen: Option<String> = if m.is_multiplatform() {
            match target {
                TestTarget::All => Some("allTests".into()),
                TestTarget::Android => has_android.then(|| "testDebugUnitTest".to_string()),
                TestTarget::Ios => kinds
                    .contains(&"iosSimulatorArm64")
                    .then(|| "iosSimulatorArm64Test".to_string())
                    .or_else(|| kinds.contains(&"iosX64").then(|| "iosX64Test".to_string())),
                TestTarget::Default => {
                    if let Some(pos) = kinds.iter().position(|k| *k == "jvm") {
                        Some(format!("{}Test", names[pos]))
                    } else if has_android {
                        Some("testDebugUnitTest".into())
                    } else {
                        Some("allTests".into())
                    }
                }
            }
        } else if m.is_android() {
            // Android modul bez KMP: `test` spustí unit testy všech variant.
            match target {
                TestTarget::All => Some("test".into()),
                TestTarget::Android | TestTarget::Default => Some("testDebugUnitTest".into()),
                TestTarget::Ios => None,
            }
        } else if m.kind == ModuleKind::Jvm {
            match target {
                TestTarget::All | TestTarget::Default => Some("test".into()),
                TestTarget::Android | TestTarget::Ios => None,
            }
        } else {
            None
        };
        if let Some(t) = chosen {
            tasks.push(task(m, &t));
        }
    }
    if tasks.is_empty() {
        if target == TestTarget::Ios && !project.has_ios() {
            return Err(PlanError::Unsupported(format!(
                "projekt ({}) nemá iOS část, testy pro iOS tu nejsou",
                project.kind.label()
            )));
        }
        let what = match target {
            TestTarget::Android => "Android",
            TestTarget::Ios => "iOS simulátor",
            _ => "tento projekt",
        };
        return Err(PlanError::NoTests(what.into()));
    }
    Ok(GradlePlan {
        label: format!("test {}", tasks.join(" ")),
        tasks,
        launch_android: None,
    })
}

pub fn plan_build(release: bool) -> GradlePlan {
    let t = if release {
        "assembleRelease"
    } else {
        "assemble"
    };
    GradlePlan {
        label: t.into(),
        tasks: vec![t.into()],
        launch_android: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(name: &str) -> Project {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(name);
        Project::load(&p).unwrap()
    }

    #[test]
    fn run_android() {
        let p = fixture("compose-mp");
        let plan = plan_run(&p, &Config::default(), RunTarget::Android, None, false).unwrap();
        assert_eq!(plan.tasks, [":composeApp:installDebug"]);
        assert_eq!(
            plan.launch_android.as_deref(),
            Some("com.example.composemp")
        );

        let p = fixture("no-ui");
        let plan = plan_run(&p, &Config::default(), RunTarget::Android, None, true).unwrap();
        assert_eq!(plan.tasks, [":androidApp:installRelease"]);
        assert_eq!(plan.launch_android.as_deref(), Some("com.example.noui"));

        assert_eq!(
            plan_run(
                &p,
                &Config::default(),
                RunTarget::Android,
                Some("nope"),
                false
            ),
            Err(PlanError::UnknownModule(":nope".into()))
        );
    }

    #[test]
    fn tests_per_target() {
        let p = fixture("no-ui");
        let c = Config::default();
        assert_eq!(
            plan_test(&p, &c, TestTarget::Default, None).unwrap().tasks,
            [":shared:jvmTest"]
        );
        assert_eq!(
            plan_test(&p, &c, TestTarget::Android, None).unwrap().tasks,
            [":shared:testDebugUnitTest"]
        );
        assert_eq!(
            plan_test(&p, &c, TestTarget::Ios, None).unwrap().tasks,
            [":shared:iosX64Test"]
        );
        assert_eq!(
            plan_test(&p, &c, TestTarget::All, None).unwrap().tasks,
            [":shared:allTests"]
        );

        let p = fixture("compose-mp");
        assert_eq!(
            plan_test(&p, &c, TestTarget::Default, None).unwrap().tasks,
            [":composeApp:testDebugUnitTest"]
        );
        assert_eq!(
            plan_test(&p, &c, TestTarget::Ios, None).unwrap().tasks,
            [":composeApp:iosSimulatorArm64Test"]
        );
    }

    #[test]
    fn android_only_project() {
        let p = fixture("android-only");
        let c = Config::default();
        let plan = plan_run(&p, &c, RunTarget::Android, None, false).unwrap();
        assert_eq!(plan.tasks, [":app:installDebug"]);
        assert_eq!(
            plan.launch_android.as_deref(),
            Some("com.example.androidonly")
        );

        assert_eq!(
            plan_test(&p, &c, TestTarget::Default, None).unwrap().tasks,
            [":app:testDebugUnitTest", ":core:testDebugUnitTest"]
        );
        assert_eq!(
            plan_test(&p, &c, TestTarget::Android, None).unwrap().tasks,
            [":app:testDebugUnitTest", ":core:testDebugUnitTest"]
        );
        assert_eq!(
            plan_test(&p, &c, TestTarget::All, None).unwrap().tasks,
            [":app:test", ":core:test"]
        );
        assert_eq!(
            plan_test(&p, &c, TestTarget::Default, Some("core"))
                .unwrap()
                .tasks,
            [":core:testDebugUnitTest"]
        );
        match plan_test(&p, &c, TestTarget::Ios, None) {
            Err(PlanError::Unsupported(msg)) => assert!(msg.contains("nemá iOS část"), "{msg}"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            plan_run(&p, &c, RunTarget::Desktop, None, false),
            Err(PlanError::Unsupported(_))
        ));
    }

    #[test]
    fn no_desktop_target() {
        let p = fixture("compose-mp");
        assert!(matches!(
            plan_run(&p, &Config::default(), RunTarget::Desktop, None, false),
            Err(PlanError::Unsupported(_))
        ));
    }
}
