//! `vitals daemons`, `vitals clean` a `vitals run ios`.

use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;

use anyhow::{bail, Result};
use vitals_core::Project;
use vitals_runner::clean::{self, human_size, CleanLevel};
use vitals_runner::daemons::{self, Daemon};
use vitals_runner::ios;

use crate::build::{self, Job};
use crate::style;

fn mb(v: Option<u64>) -> String {
    v.map(|m| {
        if m >= 1024 {
            format!("{:.1} GB", m as f64 / 1024.0)
        } else {
            format!("{m} MB")
        }
    })
    .unwrap_or_else(|| "?".into())
}

fn print_daemons(list: &[Daemon]) {
    if list.is_empty() {
        println!("Neběží žádný Gradle ani Kotlin daemon.");
        return;
    }
    println!(
        "{}",
        style::bold(&format!(
            "{:<8} {:<7} {:<12} {:>9} {:>9}",
            "PID", "Daemon", "Verze", "Paměť", "Max halda"
        ))
    );
    for d in list {
        println!(
            "{:<8} {:<7} {:<12} {:>9} {:>9}",
            d.pid,
            d.kind.label(),
            d.version.as_deref().unwrap_or("?"),
            mb(d.memory_mb),
            mb(d.max_heap_mb)
        );
    }
    let total: u64 = list.iter().filter_map(|d| d.memory_mb).sum();
    println!();
    println!("Celkem {} paměti.", mb(Some(total)));
}

/// `vitals daemons [stop [--all]]`.
pub fn daemons(path: &Path, stop: bool, all: bool, json: bool) -> Result<i32> {
    let list = daemons::list_daemons().map_err(anyhow::Error::msg)?;
    if !stop {
        if json {
            println!("{}", serde_json::to_string_pretty(&list)?);
        } else {
            print_daemons(&list);
            if !list.is_empty() {
                println!(
                    "{}",
                    style::dim("`vitals daemons stop` je zastaví přes gradlew --stop, `--all` ukončí i daemony jiných verzí.")
                );
            }
        }
        return Ok(0);
    }

    let mut failed = 0;
    if let Some(root) = Project::find_root(path) {
        match daemons::gradle_stop(&root) {
            Ok(true) => eprintln!("{} gradlew --stop", style::green("✓")),
            Ok(false) => eprintln!("{} gradlew --stop skončil chybou", style::yellow("!")),
            Err(e) => eprintln!("{} {e}", style::yellow("!")),
        }
    } else if !all {
        bail!("tady není Gradle projekt, takže gradlew --stop nejde spustit. Použij `vitals daemons stop --all`.");
    }
    if all {
        // Seznam znovu, gradlew --stop už část daemonů ukončil.
        let remaining = daemons::list_daemons().map_err(anyhow::Error::msg)?;
        for d in remaining {
            match daemons::kill(d.pid) {
                Ok(()) => eprintln!(
                    "{} ukončen {} daemon {} (PID {})",
                    style::green("✓"),
                    d.kind.label(),
                    d.version.as_deref().unwrap_or(""),
                    d.pid
                ),
                Err(e) => {
                    failed += 1;
                    eprintln!("{} {e}", style::red("✗"));
                }
            }
        }
    }
    let left = daemons::list_daemons().map_err(anyhow::Error::msg)?;
    if left.is_empty() {
        eprintln!("Neběží žádný daemon.");
    } else {
        eprintln!(
            "Stále běží {} (jiné verze Gradle nebo Kotlin daemony, ty skončí samy po nečinnosti). `--all` je ukončí.",
            style::plural(left.len(), "daemon", "daemony", "daemonů")
        );
    }
    Ok(if failed > 0 { 1 } else { 0 })
}

pub(crate) fn confirm(question: &str) -> bool {
    eprint!("{question} [a/N] ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line).is_err() {
        return false;
    }
    matches!(
        line.trim().to_lowercase().as_str(),
        "a" | "ano" | "y" | "yes"
    )
}

/// `vitals clean [úroveň] [--yes]`.
pub fn clean(
    path: &Path,
    level: Option<CleanLevel>,
    yes: bool,
    json: bool,
    verbose: bool,
) -> Result<i32> {
    let project = Project::load(path)?;
    let levels = CleanLevel::for_project(&project);
    let Some(level) = level else {
        let targets: Vec<_> = levels.iter().map(|l| clean::plan(&project, *l)).collect();
        if json {
            println!("{}", serde_json::to_string_pretty(&targets)?);
            return Ok(0);
        }
        println!(
            "{}",
            style::bold("Úrovně úklidu (nic se nemaže, vyber jednu: `vitals clean <úroveň>`):")
        );
        println!();
        for t in &targets {
            println!(
                "  {:<13} {:>8}  {}",
                style::bold(t.level.name()),
                human_size(t.bytes),
                t.level.description_for(&project)
            );
            println!(
                "  {:<13} {:>8}  {} {}",
                "",
                "",
                style::dim("Cena:"),
                style::dim(t.level.cost())
            );
        }
        return Ok(0);
    };

    if !levels.contains(&level) {
        let names: Vec<&str> = levels.iter().map(|l| l.name()).collect();
        bail!(
            "úroveň `{}` v tomhle projektu ({}) nedává smysl, použij: {}",
            level.name(),
            project.kind.label(),
            names.join(", ")
        );
    }
    if matches!(level, CleanLevel::DerivedData | CleanLevel::SpmCache) {
        if let Some(code) = macos_required(&format!("`vitals clean {}`", level.name())) {
            return Ok(code);
        }
    }
    if level.uses_gradle(&project) {
        build::install_ctrlc();
        return build::run_and_report(&project.root, &["clean".to_string()], "clean", verbose);
    }

    let target = clean::plan(&project, level);
    if target.paths.is_empty() {
        println!("Není co mazat.");
        return Ok(0);
    }
    println!(
        "{} uvolní {}:",
        style::bold(level.name()),
        human_size(target.bytes)
    );
    for (p, size) in target.paths.iter().zip(&target.sizes) {
        println!("  {:>8}  {}", human_size(*size), p.display());
    }
    println!("{} {}", style::dim("Cena:"), level.cost());
    let holds_files = matches!(
        level,
        CleanLevel::GradleCache | CleanLevel::Konan | CleanLevel::All
    );
    if level == CleanLevel::All && project.is_gradle() {
        println!(
            "{}",
            style::dim(
                "Před mazáním zastavím běžící Gradle a Kotlin daemony (drží soubory v cache)."
            )
        );
    } else if holds_files {
        let running = daemons::list_daemons().unwrap_or_default();
        if !running.is_empty() {
            println!(
                "{} běží {}, které můžou soubory držet. Doporučuju nejdřív `vitals daemons stop --all`.",
                style::yellow("Pozor:"),
                style::plural(running.len(), "daemon", "daemony", "daemonů")
            );
        }
    }
    if !yes {
        if !std::io::stdin().is_terminal() {
            bail!("mazání potvrď přepínačem --yes");
        }
        if !confirm("Smazat?") {
            println!("Nic jsem nesmazal.");
            return Ok(0);
        }
    }
    if level == CleanLevel::All && project.is_gradle() {
        let running = daemons::list_daemons().unwrap_or_default();
        if !running.is_empty() {
            let _ = daemons::gradle_stop(&project.root);
            for d in daemons::list_daemons().unwrap_or_default() {
                let _ = daemons::kill(d.pid);
            }
        }
    }
    clean::delete(&target).map_err(anyhow::Error::msg)?;
    println!(
        "{} Uvolněno {}.",
        style::green("✓"),
        human_size(target.bytes)
    );
    Ok(0)
}

pub struct IosArgs<'a> {
    pub scheme: Option<&'a str>,
    pub configuration: Option<&'a str>,
    pub simulator: Option<&'a str>,
    pub release: bool,
    pub verbose: bool,
    pub no_check: bool,
    /// `vitals run`: jak se píše spuštění iOS v příkladech (`vitals run ios`). Když je
    /// nastavené, vypíše se zvolené schéma, konfigurace a další možnosti.
    pub run_command: Option<String>,
}

/// Název systému pro hlášky.
fn os_name() -> &'static str {
    match std::env::consts::OS {
        "windows" => "Windows",
        "linux" => "Linux",
        "macos" => "macOS",
        other => other,
    }
}

/// iOS příkazy (xcodebuild, simulátor) potřebují macOS. Jinde vypíše informační
/// hlášku a vrátí exit code, se kterým příkaz skončí. Na macOS vrátí `None`.
pub fn macos_required(what: &str) -> Option<i32> {
    if cfg!(target_os = "macos") {
        return None;
    }
    eprintln!(
        "{} {what} potřebuje macOS s Xcode. Tady běží {}, takže nic nespouštím.",
        style::cyan("ℹ"),
        os_name()
    );
    eprintln!(
        "  {}",
        style::dim("Bez Macu funguje `vitals check` (statické kontroly i pro iOS) a `vitals lint ios`, pokud je nainstalovaný SwiftLint.")
    );
    Some(1)
}

/// Načte projekt a ověří, že má iOS část a že běží na macOS.
/// `Err` = chyba, `Ok(Err(code))` = skončit s kódem (informační hláška už je venku).
fn load_ios(
    path: &Path,
    command: &str,
) -> Result<std::result::Result<(Project, vitals_core::Config), i32>> {
    let (project, config) = build::load(path)?;
    if !project.has_ios() {
        bail!(
            "projekt ({}) nemá iOS část, `{command}` tu nemá co spustit",
            project.kind.label()
        );
    }
    if let Some(code) = macos_required(&format!("`{command}`")) {
        return Ok(Err(code));
    }
    Ok(Ok((project, config)))
}

/// `vitals test` a `vitals build` pro iOS aplikaci přes xcodebuild (čistý iOS projekt).
pub fn xcode(path: &Path, action: ios::XcodeAction, args: IosArgs) -> Result<i32> {
    let command = match action {
        ios::XcodeAction::Test => "vitals test",
        _ => "vitals build",
    };
    let (project, config) = match load_ios(path, command)? {
        Ok(pc) => pc,
        Err(code) => return Ok(code),
    };
    if !args.no_check {
        build::quick_check(&project, &config);
    }
    let plan = ios::plan_ios(
        &project,
        &config,
        args.scheme,
        args.configuration,
        args.release,
    )
    .map_err(anyhow::Error::msg)?;
    let sim = if action == ios::XcodeAction::Test {
        let sims = ios::list_simulators().map_err(anyhow::Error::msg)?;
        let wanted = args.simulator.or(config.run.ios_simulator.as_deref());
        let sim = ios::choose_simulator(&sims, wanted).map_err(anyhow::Error::msg)?;
        eprintln!(
            "{} {} ({})",
            style::dim("Simulátor:"),
            sim.name,
            sim.runtime.replace('-', ".").replacen('.', " ", 1)
        );
        Some(sim)
    } else {
        None
    };
    let xc_args = plan.args_for(action, sim.as_ref());
    let mut cmd = std::process::Command::new("xcodebuild");
    cmd.args(&xc_args)
        .current_dir(plan.container.workdir(&project.root));
    build::install_ctrlc();
    build::run_job(
        &project.root,
        Job::Process {
            cmd: Box::new(cmd),
            display: format!("xcodebuild {}", xc_args.join(" ")),
        },
        match action {
            ios::XcodeAction::Test => "test-ios",
            _ => "build-ios",
        },
        args.verbose,
    )
}

/// `vitals run ios`: xcodebuild pro simulátor, instalace a spuštění.
pub fn run_ios(path: &Path, args: IosArgs) -> Result<i32> {
    let (project, config) = match load_ios(path, "vitals run ios")? {
        Ok(pc) => pc,
        Err(code) => return Ok(code),
    };
    if !args.no_check {
        build::quick_check(&project, &config);
    }
    let plan = ios::plan_ios(
        &project,
        &config,
        args.scheme,
        args.configuration,
        args.release,
    )
    .map_err(anyhow::Error::msg)?;
    if let Some(cmd) = &args.run_command {
        crate::run::print_ios_options(&plan, cmd);
    }
    let sims = ios::list_simulators().map_err(anyhow::Error::msg)?;
    let wanted = args.simulator.or(config.run.ios_simulator.as_deref());
    let sim = ios::choose_simulator(&sims, wanted).map_err(anyhow::Error::msg)?;
    eprintln!(
        "{} {} ({})",
        style::dim("Simulátor:"),
        sim.name,
        sim.runtime.replace('-', ".").replacen('.', " ", 1)
    );
    if let Some(warning) = ios::boot(&sim).map_err(anyhow::Error::msg)? {
        eprintln!("{} {warning}", style::yellow("!"));
    }

    let xc_args = plan.xcodebuild_args(&sim);
    let mut cmd = std::process::Command::new("xcodebuild");
    cmd.args(&xc_args)
        .current_dir(plan.container.workdir(&project.root));
    build::install_ctrlc();
    let code = build::run_job(
        &project.root,
        Job::Process {
            cmd: Box::new(cmd),
            display: format!("xcodebuild {}", xc_args.join(" ")),
        },
        "run-ios",
        args.verbose,
    )?;
    if code != 0 {
        return Ok(code);
    }

    let app = ios::find_app(&plan.products_dir(&project.root)).map_err(anyhow::Error::msg)?;
    let bundle = ios::bundle_id(&app).map_err(anyhow::Error::msg)?;
    eprintln!("{} {bundle}", style::dim("Spouštím"));
    ios::install_and_launch(&sim, &app, &bundle).map_err(anyhow::Error::msg)?;
    eprintln!(
        "{} Aplikace běží v simulátoru {}.",
        style::green("✓"),
        sim.name
    );
    Ok(0)
}
