//! Překlad krátkých příkazů (`vitals run android`, `vitals test ios`) na Gradle tasky
//! podle modelu projektu.

use vitals_core::project::{ANDROID_APP_PLUGIN, COMPOSE_MP_PLUGIN};
use vitals_core::{Config, Module, ModuleKind, Project};

use crate::variants::{AndroidVariants, Variant};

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
    /// `vitals run android`: zvolená varianta a ostatní varianty modulu.
    pub variants: Option<VariantInfo>,
}

/// Varianta, kterou `vitals run android` spouští, a jaké další modul má.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantInfo {
    pub module: String,
    pub chosen: Variant,
    /// Všechny varianty nalezené v build skriptu (včetně zvolené).
    pub all: Vec<Variant>,
    /// Zvolená přes `--variant`, `--release` nebo vitals.toml (ne výchozí debug).
    pub explicit: bool,
    /// Varianta z `--variant` v build skriptu není (může být z convention pluginu).
    pub unknown: bool,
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
    variant: Option<&str>,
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
            let parsed = m
                .script
                .as_ref()
                .map(AndroidVariants::parse)
                .unwrap_or_default();
            let wanted = variant.or(if release {
                None
            } else {
                config.run.android_variant.as_deref()
            });
            let (chosen, unknown) = match wanted {
                Some(name) => {
                    match parsed.find_for(name, if release { "release" } else { "debug" }) {
                        Some(v) => (v, false),
                        None => (
                            Variant {
                                name: name.to_string(),
                                flavors: Vec::new(),
                                build_type: String::new(),
                                app_id: None,
                            },
                            true,
                        ),
                    }
                }
                None => (
                    parsed.default_variant(if release { "release" } else { "debug" }),
                    false,
                ),
            };
            let install = task(m, &chosen.install_task());
            let app_id = chosen
                .app_id
                .clone()
                .or_else(|| m.application_id())
                .or_else(|| m.namespace());
            Ok(GradlePlan {
                label: install.clone(),
                tasks: vec![install],
                launch_android: app_id,
                variants: Some(VariantInfo {
                    module: m.path.clone(),
                    all: parsed.variants(),
                    explicit: wanted.is_some() || release,
                    chosen,
                    unknown,
                }),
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
                variants: None,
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
                variants: None,
            })
        }
    }
}

/// Co jde v projektu spustit přes `vitals run`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppTarget {
    Android,
    Ios,
    Desktop,
    Web,
}

impl AppTarget {
    pub fn name(self) -> &'static str {
        match self {
            AppTarget::Android => "android",
            AppTarget::Ios => "ios",
            AppTarget::Desktop => "desktop",
            AppTarget::Web => "web",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AppTarget::Android => "Android",
            AppTarget::Ios => "iOS",
            AppTarget::Desktop => "desktop",
            AppTarget::Web => "web",
        }
    }

    pub fn parse(s: &str) -> Option<AppTarget> {
        match s.trim().to_lowercase().as_str() {
            "android" => Some(AppTarget::Android),
            "ios" => Some(AppTarget::Ios),
            "desktop" | "jvm" => Some(AppTarget::Desktop),
            "web" | "wasm" | "js" => Some(AppTarget::Web),
            _ => None,
        }
    }
}

/// Aplikace, které projekt má, v pořadí Android, iOS, desktop, web.
pub fn app_targets(project: &Project) -> Vec<AppTarget> {
    let mut out = Vec::new();
    if project
        .modules
        .iter()
        .any(|m| m.kind == ModuleKind::AndroidApp || m.has_plugin(ANDROID_APP_PLUGIN))
    {
        out.push(AppTarget::Android);
    }
    if !project.ios_apps.is_empty() {
        out.push(AppTarget::Ios);
    }
    let kmp_ui = || {
        project
            .multiplatform_modules()
            .filter(|m| m.has_plugin(COMPOSE_MP_PLUGIN))
    };
    if kmp_ui().any(|m| target_kinds(m).contains(&"jvm")) {
        out.push(AppTarget::Desktop);
    }
    if kmp_ui().any(|m| {
        let k = target_kinds(m);
        k.contains(&"wasmJs") || k.contains(&"js")
    }) {
        out.push(AppTarget::Web);
    }
    out
}

/// Výběr cíle pro samotné `vitals run`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetChoice {
    pub target: AppTarget,
    /// Ostatní aplikace v projektu, které jde spustit jménem.
    pub others: Vec<AppTarget>,
    /// Cíl přišel z vitals.toml (`[run] target`).
    pub from_config: bool,
}

/// Vybere, co spustit, když `vitals run` dostane jen projekt: jediná aplikace v projektu,
/// `[run] target` z vitals.toml, jinak Android (jde všude a nepotřebuje Mac).
pub fn choose_app_target(project: &Project, config: &Config) -> Result<TargetChoice, PlanError> {
    let available = app_targets(project);
    if available.is_empty() {
        return Err(PlanError::Unsupported(format!(
            "projekt ({}) nemá aplikaci, kterou by šlo spustit (Android aplikaci, Xcode projekt ani desktop/web target s Compose Multiplatform)",
            project.kind.label()
        )));
    }
    if let Some(name) = config.run.target.as_deref() {
        let wanted = AppTarget::parse(name).ok_or_else(|| {
            PlanError::Unsupported(format!(
                "[run] target = \"{name}\" ve vitals.toml není platný cíl (android, ios, desktop, web)"
            ))
        })?;
        if !available.contains(&wanted) {
            return Err(PlanError::Unsupported(format!(
                "[run] target = \"{name}\" ve vitals.toml, ale projekt {} aplikaci nemá",
                wanted.label()
            )));
        }
        return Ok(TargetChoice {
            target: wanted,
            others: available.into_iter().filter(|t| *t != wanted).collect(),
            from_config: true,
        });
    }
    let target = available[0];
    Ok(TargetChoice {
        target,
        others: available[1..].to_vec(),
        from_config: false,
    })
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
        let unit_tests = || {
            m.script
                .as_ref()
                .map(AndroidVariants::parse)
                .unwrap_or_default()
                .unit_test_task()
        };
        let chosen: Option<String> = if m.is_multiplatform() {
            match target {
                TestTarget::All => Some("allTests".into()),
                TestTarget::Android => has_android.then(unit_tests),
                TestTarget::Ios => kinds
                    .contains(&"iosSimulatorArm64")
                    .then(|| "iosSimulatorArm64Test".to_string())
                    .or_else(|| kinds.contains(&"iosX64").then(|| "iosX64Test".to_string())),
                TestTarget::Default => {
                    if let Some(pos) = kinds.iter().position(|k| *k == "jvm") {
                        Some(format!("{}Test", names[pos]))
                    } else if has_android {
                        Some(unit_tests())
                    } else {
                        Some("allTests".into())
                    }
                }
            }
        } else if m.is_android() {
            // Android modul bez KMP: `test` spustí unit testy všech variant.
            match target {
                TestTarget::All => Some("test".into()),
                TestTarget::Android | TestTarget::Default => Some(unit_tests()),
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
        variants: None,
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
        variants: None,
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
    fn flavored_project_tests_and_flavor_shorthand() {
        let p = fixture("android-flavors");
        let c = Config::default();
        // testDebugUnitTest je s flavory nejednoznačný, Gradle by ho odmítl.
        assert_eq!(
            plan_test(&p, &c, TestTarget::Default, None).unwrap().tasks,
            [":app:testPlayDebugUnitTest"]
        );
        assert_eq!(
            plan_test(&p, &c, TestTarget::Android, None).unwrap().tasks,
            [":app:testPlayDebugUnitTest"]
        );
        let plan = plan_run(&p, &c, RunTarget::Android, None, false, Some("huawei")).unwrap();
        assert_eq!(plan.tasks, [":app:installHuaweiDebug"]);
        assert!(!plan.variants.unwrap().unknown);
        let plan = plan_run(&p, &c, RunTarget::Android, None, true, Some("huawei")).unwrap();
        assert_eq!(plan.tasks, [":app:installHuaweiRelease"]);
    }

    #[test]
    fn run_android() {
        let p = fixture("compose-mp");
        let plan = plan_run(
            &p,
            &Config::default(),
            RunTarget::Android,
            None,
            false,
            None,
        )
        .unwrap();
        assert_eq!(plan.tasks, [":composeApp:installDebug"]);
        assert_eq!(
            plan.launch_android.as_deref(),
            Some("com.example.composemp")
        );

        let p = fixture("no-ui");
        let plan = plan_run(&p, &Config::default(), RunTarget::Android, None, true, None).unwrap();
        assert_eq!(plan.tasks, [":androidApp:installRelease"]);
        assert_eq!(plan.launch_android.as_deref(), Some("com.example.noui"));

        assert_eq!(
            plan_run(
                &p,
                &Config::default(),
                RunTarget::Android,
                Some("nope"),
                false,
                None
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
        let plan = plan_run(&p, &c, RunTarget::Android, None, false, None).unwrap();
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
            plan_run(&p, &c, RunTarget::Desktop, None, false, None),
            Err(PlanError::Unsupported(_))
        ));
    }

    #[test]
    fn no_desktop_target() {
        let p = fixture("compose-mp");
        assert!(matches!(
            plan_run(
                &p,
                &Config::default(),
                RunTarget::Desktop,
                None,
                false,
                None
            ),
            Err(PlanError::Unsupported(_))
        ));
    }
}
