//! `vitals run [android|ios|desktop|web]`: bez cíle pozná typ projektu a spustí jeho
//! aplikaci. Spouští debug, a vypíše, jaké další varianty, schémata a konfigurace existují.

use std::path::Path;

use anyhow::{bail, Result};
use vitals_core::Project;
use vitals_runner::devices::{DeviceKind, Platform as DevicePlatform};
use vitals_runner::ios::{ConfigurationSource, IosPlan};
use vitals_runner::tasks::{app_targets, choose_app_target, AppTarget, VariantInfo};
use vitals_runner::variants::Variant;
use vitals_runner::RunTarget;

use crate::{build, ops, style};

/// Kolik dalších variant/schémat vypsat, než se zbytek schová za `--list`.
const MAX_LISTED: usize = 8;

pub struct RunArgs<'a> {
    pub target: Option<AppTarget>,
    pub module: Option<&'a str>,
    pub release: bool,
    pub variant: Option<&'a str>,
    pub scheme: Option<&'a str>,
    pub configuration: Option<&'a str>,
    pub simulator: Option<&'a str>,
    pub device: Option<&'a str>,
    pub list: bool,
    pub exec: build::ExecOptions,
}

/// Jak se v příkladech píše spuštění daného cíle. V projektu s jedinou aplikací stačí
/// `vitals run`, jinak `vitals run android`.
pub fn command_for(project: &Project, target: AppTarget) -> String {
    if app_targets(project).len() <= 1 {
        "vitals run".to_string()
    } else {
        format!("vitals run {}", target.name())
    }
}

/// Uvozovky kolem názvu s mezerou (`--scheme "App Staging"`).
fn shell_arg(s: &str) -> String {
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || "-_.:".contains(c))
    {
        s.to_string()
    } else {
        format!("\"{}\"", s.replace('"', "\\\""))
    }
}

pub fn run(path: &Path, mut a: RunArgs) -> Result<i32> {
    let (project, config) = build::load(path)?;
    if a.list {
        print_list(&project, &config);
        return Ok(0);
    }

    // --device: podle zařízení se pozná platforma, emulátor se nastartuje.
    if let Some(q) = a.device {
        if a.simulator.is_some() {
            bail!("použij jen --device (--simulator je starší název pro totéž u iOS)");
        }
        let d = crate::devices::resolve(&project.root, q)?;
        let platform = match d.platform {
            DevicePlatform::Android => AppTarget::Android,
            DevicePlatform::Ios => AppTarget::Ios,
        };
        if let Some(t) = a.target {
            if t != platform {
                bail!(
                    "{} je {} zařízení, ale spouštíš `vitals run {}`",
                    d.name,
                    platform.label(),
                    t.name()
                );
            }
        }
        a.target = Some(platform);
        match d.platform {
            DevicePlatform::Android => {
                let serial = crate::devices::prepare_android(&project.root, &d)?;
                // Gradle (installDebug) i adb respektují ANDROID_SERIAL.
                std::env::set_var("ANDROID_SERIAL", &serial);
            }
            DevicePlatform::Ios => {
                if d.kind == DeviceKind::Physical {
                    bail!(
                        "spouštění na fyzickém iPhonu ({}) Vitals zatím neumí (potřebuje podepisování), použij simulátor nebo Xcode",
                        d.name
                    );
                }
                // RunArgs drží &str po celý běh příkazu, jednorázový leak nevadí.
                a.simulator = Some(Box::leak(d.id.clone().into_boxed_str()));
            }
        }
    }

    let android_only = a.variant.is_some();
    let ios_only = a.target.is_none()
        && (a.scheme.is_some() || a.configuration.is_some() || a.simulator.is_some());
    let target = match a.target {
        Some(t) => t,
        None if android_only && ios_only => bail!(
            "--variant je pro Android a --scheme/--configuration/--simulator pro iOS. Vyber platformu: `vitals run android` nebo `vitals run ios`."
        ),
        None if android_only => AppTarget::Android,
        None if ios_only => AppTarget::Ios,
        None => {
            let choice = choose_app_target(&project, &config)?;
            announce(&project, &choice);
            choice.target
        }
    };
    if a.variant.is_some() && target != AppTarget::Android {
        bail!("--variant patří k Androidu (`vitals run android --variant <název>`)");
    }

    match target {
        AppTarget::Ios => ops::run_ios(
            &project.root,
            ops::IosArgs {
                scheme: a.scheme,
                configuration: a.configuration,
                simulator: a.simulator,
                release: a.release,
                verbose: a.exec.verbose,
                no_check: a.exec.no_check,
                run_command: Some(command_for(&project, AppTarget::Ios)),
            },
        ),
        other => {
            if a.scheme.is_some() || a.configuration.is_some() || a.simulator.is_some() {
                bail!("--scheme, --configuration a --simulator patří k iOS (`vitals run ios`)");
            }
            let rt = match other {
                AppTarget::Android => RunTarget::Android,
                AppTarget::Desktop => RunTarget::Desktop,
                AppTarget::Web => RunTarget::Web,
                AppTarget::Ios => unreachable!(),
            };
            run_gradle_app(&project, &config, rt, other, &a)
        }
    }
}

/// Řekne, co `vitals run` bez cíle vybral a jak spustit ostatní.
fn announce(project: &Project, choice: &vitals_runner::tasks::TargetChoice) {
    let why = if choice.from_config {
        " (podle [run] target ve vitals.toml)".to_string()
    } else {
        String::new()
    };
    eprintln!(
        "{} {} → spouštím {}{why}",
        style::dim("Projekt:"),
        project.kind.label(),
        style::bold(choice.target.label())
    );
    if choice.others.is_empty() {
        return;
    }
    let others: Vec<String> = choice
        .others
        .iter()
        .map(|t| format!("{}: `vitals run {}`", t.label(), t.name()))
        .collect();
    eprintln!("  {}", style::dim(&format!("Další: {}", others.join(", "))));
    if !choice.from_config {
        let hint = match choice.others.first() {
            Some(t) => t.name(),
            None => "ios",
        };
        eprintln!(
            "  {}",
            style::dim(&format!(
                "Výchozí změníš ve vitals.toml: [run] target = \"{hint}\""
            ))
        );
    }
    eprintln!();
}

fn run_gradle_app(
    project: &Project,
    config: &vitals_core::Config,
    target: RunTarget,
    app: AppTarget,
    a: &RunArgs,
) -> Result<i32> {
    if !project.is_gradle() {
        bail!(
            "projekt ({}) nemá Gradle, `vitals run {}` tu nejde. Aplikaci spustíš přes `vitals run ios`.",
            project.kind.label(),
            app.name()
        );
    }
    if target == RunTarget::Android {
        choose_android_device(project)?;
    }
    let plan = vitals_runner::plan_run(project, config, target, a.module, a.release, a.variant)?;
    if let Some(info) = &plan.variants {
        print_variants(info, &command_for(project, AppTarget::Android));
    }
    build::install_ctrlc();
    build::execute(project, config, plan, &a.exec)
}

/// Bez --device: s víc připojenými zařízeními se zeptá, bez žádného nastartuje emulátor.
fn choose_android_device(project: &Project) -> Result<()> {
    if std::env::var_os("ANDROID_SERIAL").is_some() {
        return Ok(());
    }
    // Když adb nejde spustit, nic nekontroluj; chybu ukáže až instalace.
    let Some(connected) = vitals_runner::devices::android_connected(&project.root) else {
        return Ok(());
    };
    let online: Vec<_> = connected.iter().filter(|d| d.online).collect();
    match online.len() {
        1 => Ok(()),
        0 => {
            let avds = vitals_runner::devices::android_avds(&project.root, &connected);
            let Some(avd) = avds.first() else {
                eprintln!(
                    "{} není připojené žádné Android zařízení ani emulátor. Připoj telefon s laděním přes USB, nebo vytvoř emulátor v Android Studiu (Device Manager).",
                    style::yellow("Pozor:")
                );
                return Ok(());
            };
            let serial = crate::devices::prepare_android(&project.root, avd)?;
            std::env::set_var("ANDROID_SERIAL", serial);
            if avds.len() > 1 {
                eprintln!(
                    "  {}",
                    style::dim(
                        "Jiný emulátor: `vitals run --device <název>` (seznam `vitals devices`)."
                    )
                );
            }
            Ok(())
        }
        _ => {
            let names: Vec<String> = online
                .iter()
                .map(|d| format!("{} ({})", d.name, d.id))
                .collect();
            bail!(
                "je připojeno víc Android zařízení: {}. Vyber jedno přes `vitals run --device <název nebo serial>`.",
                names.join(", ")
            )
        }
    }
}

/// Příklad příkazu pro variantu: `--release` pro obyčejný release, jinak `--variant`.
fn variant_command(prefix: &str, v: &Variant, has_flavors: bool) -> String {
    if !has_flavors && v.name == "release" {
        format!("{prefix} --release")
    } else if !has_flavors && v.name == "debug" {
        prefix.to_string()
    } else {
        format!("{prefix} --variant {}", v.name)
    }
}

fn print_variants(info: &VariantInfo, prefix: &str) {
    let has_flavors = info.all.iter().any(|v| !v.flavors.is_empty());
    if info.unknown {
        let known: Vec<&str> = info.all.iter().map(|v| v.name.as_str()).collect();
        eprintln!(
            "{} varianta `{}` v build skriptu {} není (našel jsem: {}). Zkouším ji i tak, může přijít z convention pluginu.",
            style::yellow("!"),
            info.chosen.name,
            info.module,
            known.join(", ")
        );
        eprintln!();
        return;
    }
    let note = if info.explicit {
        String::new()
    } else if info.chosen.flavors.is_empty() {
        " (výchozí)".to_string()
    } else {
        format!(
            " (výchozí: build typ {}, flavor {})",
            info.chosen.build_type,
            info.chosen.flavors.join(" + ")
        )
    };
    eprintln!(
        "{} {}{note}",
        style::dim("Varianta:"),
        style::bold(&info.chosen.name)
    );
    let mut others: Vec<&Variant> = info
        .all
        .iter()
        .filter(|v| v.name != info.chosen.name)
        .collect();
    // Debug varianty jako první, pak ostatní v pořadí z build skriptu.
    others.sort_by_key(|v| !v.is_debug());
    print_others(
        "Další varianty",
        others
            .iter()
            .map(|v| (v.name.clone(), variant_command(prefix, v, has_flavors)))
            .collect(),
        &format!("{prefix} --list"),
    );
}

/// Vypíše seznam `název  příkaz`, nejvýš `MAX_LISTED` řádků.
fn print_others(title: &str, items: Vec<(String, String)>, list_cmd: &str) {
    if items.is_empty() {
        eprintln!();
        return;
    }
    eprintln!("{}", style::dim(&format!("{title}:")));
    let width = items
        .iter()
        .take(MAX_LISTED)
        .map(|(n, _)| n.chars().count())
        .max()
        .unwrap_or(0);
    for (name, cmd) in items.iter().take(MAX_LISTED) {
        eprintln!("  {name:<width$}  {}", style::dim(cmd), width = width);
    }
    if items.len() > MAX_LISTED {
        eprintln!(
            "  {}",
            style::dim(&format!(
                "… a {} další, všechny ukáže `{list_cmd}`",
                items.len() - MAX_LISTED
            ))
        );
    }
    eprintln!();
}

/// Zvolené schéma a konfigurace pro iOS a jaké další jsou.
pub fn print_ios_options(plan: &IosPlan, prefix: &str) {
    let why = match plan.configuration_source {
        ConfigurationSource::Scheme => " (z Run akce schématu)",
        ConfigurationSource::Default => " (výchozí)",
        _ => "",
    };
    eprintln!(
        "{} {}  {} {}{why}",
        style::dim("Schéma:"),
        style::bold(&plan.scheme),
        style::dim("Konfigurace:"),
        style::bold(&plan.configuration)
    );
    let schemes: Vec<(String, String)> = plan
        .schemes
        .iter()
        .filter(|s| **s != plan.scheme)
        .map(|s| (s.clone(), format!("{prefix} --scheme {}", shell_arg(s))))
        .collect();
    let configs: Vec<(String, String)> = plan
        .configurations
        .iter()
        .filter(|c| **c != plan.configuration)
        .map(|c| {
            let cmd = if c == "Release" {
                format!("{prefix} --release")
            } else {
                format!("{prefix} --configuration {}", shell_arg(c))
            };
            (c.clone(), cmd)
        })
        .collect();
    let list_cmd = format!("{prefix} --list");
    if schemes.is_empty() && configs.is_empty() {
        eprintln!();
        return;
    }
    if !schemes.is_empty() {
        print_others("Další schémata", schemes, &list_cmd);
    }
    if !configs.is_empty() {
        print_others("Další konfigurace", configs, &list_cmd);
    }
}

/// `vitals run --list`: co všechno jde v projektu spustit a jakým příkazem.
fn print_list(project: &Project, config: &vitals_core::Config) {
    let targets = app_targets(project);
    if targets.is_empty() {
        println!(
            "Projekt ({}) nemá aplikaci, kterou by šlo spustit.",
            project.kind.label()
        );
        return;
    }
    let default = choose_app_target(project, config).ok().map(|c| c.target);
    println!("{} {}", style::bold("Projekt:"), project.kind.label());
    for t in &targets {
        let prefix = command_for(project, *t);
        let mark = if Some(*t) == default {
            format!("  {}", style::dim("(spustí samotné `vitals run`)"))
        } else {
            String::new()
        };
        println!();
        match t {
            AppTarget::Android => {
                match vitals_runner::plan_run(
                    project,
                    config,
                    RunTarget::Android,
                    None,
                    false,
                    None,
                ) {
                    Ok(plan) => {
                        let info = plan.variants.expect("android plán má varianty");
                        let has_flavors = info.all.iter().any(|v| !v.flavors.is_empty());
                        println!("{} ({}){mark}", style::bold("Android"), info.module);
                        for v in &info.all {
                            let star = if v.name == info.chosen.name { "*" } else { " " };
                            let app = v
                                .app_id
                                .as_deref()
                                .map(|id| format!("  {}", style::dim(id)))
                                .unwrap_or_default();
                            println!(
                                " {star} {:<24} {}{app}",
                                v.name,
                                variant_command(&prefix, v, has_flavors)
                            );
                        }
                    }
                    Err(e) => println!("{}{mark}\n  {e}", style::bold("Android")),
                }
            }
            AppTarget::Ios => {
                println!("{}{mark}", style::bold("iOS"));
                match vitals_runner::ios::plan_ios(project, config, None, None, false) {
                    Ok(plan) => {
                        println!("  Schémata:");
                        let schemes = if plan.schemes.is_empty() {
                            vec![plan.scheme.clone()]
                        } else {
                            plan.schemes.clone()
                        };
                        for s in &schemes {
                            let star = if *s == plan.scheme { "*" } else { " " };
                            println!(" {star} {:<24} {prefix} --scheme {}", s, shell_arg(s));
                        }
                        println!("  Konfigurace:");
                        let configs = if plan.configurations.is_empty() {
                            vec!["Debug".to_string(), "Release".to_string()]
                        } else {
                            plan.configurations.clone()
                        };
                        for c in &configs {
                            let star = if *c == plan.configuration { "*" } else { " " };
                            println!(
                                " {star} {:<24} {prefix} --configuration {}",
                                c,
                                shell_arg(c)
                            );
                        }
                        if !cfg!(target_os = "macos") {
                            println!("  {}", style::dim("Spuštění iOS potřebuje macOS s Xcode."));
                        }
                    }
                    Err(e) => println!("  {e}"),
                }
            }
            AppTarget::Desktop => {
                println!("{}{mark}", style::bold("Desktop (JVM)"));
                println!("   {prefix}");
                println!("   {prefix} --release");
            }
            AppTarget::Web => {
                println!("{}{mark}", style::bold("Web"));
                println!("   {prefix}");
            }
        }
    }
    println!();
    println!(
        "{}",
        style::dim("* = výchozí. Výchozí platformu, variantu a konfiguraci jde nastavit ve vitals.toml v sekci [run].")
    );
}
