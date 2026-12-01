//! `vitals logs` a `vitals crash`.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use vitals_core::{Config, Project};
use vitals_runner::logs::{self, Level, LogcatLine};
use vitals_runner::tasks::{AppTarget, RunTarget};

use crate::style;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Android,
    Ios,
}

pub struct LogsArgs<'a> {
    pub path: &'a Path,
    pub platform: Option<Platform>,
    pub app: Option<String>,
    pub device: Option<String>,
    pub module: Option<String>,
    pub variant: Option<String>,
    pub level: Level,
    pub grep: Option<String>,
    pub clear: bool,
    pub console: bool,
}

pub struct CrashArgs<'a> {
    pub path: &'a Path,
    pub platform: Option<Platform>,
    pub app: Option<String>,
    pub device: Option<String>,
    pub module: Option<String>,
    pub variant: Option<String>,
    pub all: bool,
    pub json: bool,
}

fn choose_platform(
    project: &Project,
    config: &Config,
    wanted: Option<Platform>,
) -> Result<Platform> {
    if let Some(p) = wanted {
        return Ok(p);
    }
    let choice = vitals_runner::tasks::choose_app_target(project, config)?;
    match choice.target {
        AppTarget::Android => Ok(Platform::Android),
        AppTarget::Ios => Ok(Platform::Ios),
        other => bail!(
            "logy {} aplikace vypisuje přímo `vitals run {}` do terminálu",
            other.label(),
            other.name()
        ),
    }
}

/// applicationId aplikace (z --app, jinak z build varianty jako u `vitals run`).
fn android_app_id(
    project: &Project,
    config: &Config,
    app: Option<&str>,
    module: Option<&str>,
    variant: Option<&str>,
) -> Result<String> {
    if let Some(a) = app {
        return Ok(a.to_string());
    }
    let plan =
        vitals_runner::plan_run(project, config, RunTarget::Android, module, false, variant)?;
    plan.launch_android.ok_or_else(|| {
        anyhow!("nepodařilo se zjistit applicationId aplikace, zadej ho přes --app com.example.app")
    })
}

fn adb(root: &Path, device: Option<&str>) -> Command {
    let mut c = Command::new(vitals_runner::android::find_adb(root));
    if let Some(d) = device {
        c.args(["-s", d]);
    }
    c
}

/// Ověří, že je připojené právě jedno zařízení (nebo to vybrané).
fn check_device(root: &Path, device: Option<&str>) -> Result<()> {
    let out = adb(root, device).arg("get-state").output().map_err(|e| {
        anyhow!("nejde spustit adb: {e}. Nastav ANDROID_HOME nebo přidej platform-tools do PATH.")
    })?;
    let err = String::from_utf8_lossy(&out.stderr);
    if out.status.success() {
        return Ok(());
    }
    if err.contains("more than one") {
        bail!("je připojeno víc zařízení, vyber jedno přes --device <serial> (seznam ukáže `adb devices`)");
    }
    if err.contains("not found") && device.is_some() {
        bail!("zařízení {} není připojené", device.unwrap_or_default());
    }
    bail!("není připojené žádné zařízení ani spuštěný emulátor")
}

fn pidof(root: &Path, device: Option<&str>, app_id: &str) -> Option<u32> {
    let out = adb(root, device)
        .args(["shell", "pidof", "-s", app_id])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

static START_PROC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Start proc (\d+):([^/\s]+)").unwrap());

fn paint_level(level: Level, s: &str) -> String {
    match level {
        Level::Fatal | Level::Error => style::red(s),
        Level::Warn => style::yellow(s),
        Level::Info => s.to_string(),
        Level::Debug | Level::Verbose => style::dim(s),
    }
}

fn grep_regex(grep: Option<&str>) -> Result<Option<Regex>> {
    grep.map(|g| Regex::new(&format!("(?i){g}")).with_context(|| format!("neplatný --grep `{g}`")))
        .transpose()
}

pub fn logs(a: LogsArgs) -> Result<i32> {
    let project = Project::load(a.path)?;
    let config = Config::load(&project.root).context("chyba v konfiguraci")?;
    match choose_platform(&project, &config, a.platform)? {
        Platform::Android => android_logs(&project, &config, &a),
        Platform::Ios => {
            if let Some(code) = crate::ops::macos_required("`vitals logs ios` (log ze simulátoru)")
            {
                return Ok(code);
            }
            ios_logs(&project, &a)
        }
    }
}

fn android_logs(project: &Project, config: &Config, a: &LogsArgs) -> Result<i32> {
    let root = &project.root;
    let app_id = android_app_id(
        project,
        config,
        a.app.as_deref(),
        a.module.as_deref(),
        a.variant.as_deref(),
    )?;
    let device = a.device.as_deref();
    check_device(root, device)?;
    let grep = grep_regex(a.grep.as_deref())?;
    let packages = logs::own_packages(project, &app_id);
    if a.clear {
        let _ = adb(root, device).args(["logcat", "-c"]).status();
    }

    let pid = Arc::new(AtomicU32::new(pidof(root, device, &app_id).unwrap_or(0)));
    let done = Arc::new(AtomicBool::new(false));
    eprintln!(
        "{} {}{}",
        style::bold("Logy aplikace"),
        style::cyan(&app_id),
        style::dim(
            match pid.load(Ordering::SeqCst) {
                0 => " (zatím neběží, čekám na spuštění; Ctrl+C ukončí)".to_string(),
                p => format!(" (PID {p}; Ctrl+C ukončí)"),
            }
            .as_str()
        )
    );

    // PID se hlídá i průběžně: aplikace se může restartovat nebo spustit později.
    {
        let (pid, done, root, app_id) = (pid.clone(), done.clone(), root.clone(), app_id.clone());
        let device = a.device.clone();
        std::thread::spawn(move || {
            while !done.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1500));
                if let Some(p) = pidof(&root, device.as_deref(), &app_id) {
                    pid.store(p, Ordering::SeqCst);
                }
            }
        });
    }

    let mut child = adb(root, device)
        .args(["logcat", "-v", "threadtime", "-T", "300"])
        .stdout(Stdio::piped())
        .spawn()
        .context("nejde spustit adb logcat")?;
    let stdout = child.stdout.take().context("adb logcat bez výstupu")?;
    let mut shown_pid = 0u32;
    let mut crashes = 0usize;
    let mut in_crash = false;
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        let Some(l) = LogcatLine::parse(&line) else {
            continue;
        };
        if let Some(c) = START_PROC.captures(&l.message) {
            if &c[2] == app_id {
                if let Ok(p) = c[1].parse() {
                    pid.store(p, Ordering::SeqCst);
                }
            }
        }
        let current = pid.load(Ordering::SeqCst);
        let system = logs::is_system_line_about(&l, &app_id);
        if l.pid != current && !system {
            continue;
        }
        if !system && current != shown_pid {
            if shown_pid != 0 {
                println!(
                    "{}",
                    style::dim(&format!("──── aplikace běží znovu (PID {current}) ────"))
                );
            }
            shown_pid = current;
        }
        if l.starts_crash() {
            in_crash = true;
            crashes += 1;
            println!();
            println!("{}", style::red(&style::bold("💥 Aplikace spadla")));
        } else if in_crash && l.tag != "AndroidRuntime" && l.tag != "DEBUG" {
            in_crash = false;
            println!(
                "{}",
                style::dim("   Celý pád znovu ukáže `vitals crash android`.")
            );
            println!();
        }
        if !in_crash && !system && l.level < a.level {
            continue;
        }
        if let Some(re) = &grep {
            if !in_crash && !re.is_match(&l.tag) && !re.is_match(&l.message) {
                continue;
            }
        }
        let text = format!("{} {} {}: {}", l.time, l.level.letter(), l.tag, l.message);
        let painted = if in_crash {
            if logs::is_own_frame(&l.message, &packages) {
                style::bold(&style::red(&text))
            } else if l.message.trim_start().starts_with("at ") {
                style::dim(&text)
            } else {
                style::red(&text)
            }
        } else if system {
            style::yellow(&text)
        } else {
            paint_level(l.level, &text)
        };
        println!("{painted}");
    }
    done.store(true, Ordering::SeqCst);
    let status = child.wait()?;
    if crashes > 0 {
        eprintln!("{}", style::red(&format!("Pádů během výpisu: {crashes}.")));
    }
    Ok(if status.success() { 0 } else { 1 })
}

/// Postavená `.app` z `vitals run ios` (kvůli bundle ID a názvu procesu).
fn built_app(project: &Project) -> Option<PathBuf> {
    let products = project.root.join(".vitals/ios-build/Build/Products");
    let mut apps: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&products)
        .ok()?
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .ends_with("-iphonesimulator")
        })
        .flat_map(|e| std::fs::read_dir(e.path()).into_iter().flatten().flatten())
        .filter(|e| e.path().extension().is_some_and(|x| x == "app"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    apps.sort();
    apps.pop().map(|(_, p)| p)
}

struct IosApp {
    bundle_id: Option<String>,
    process: Option<String>,
}

fn ios_app(project: &Project, app: Option<&str>) -> IosApp {
    let built = built_app(project);
    let process = built
        .as_ref()
        .and_then(|a| a.file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .or_else(|| {
            vitals_runner::ios::find_container(project)
                .ok()
                .map(|c| c.default_scheme())
        });
    let bundle_id = app
        .map(str::to_string)
        .or_else(|| {
            built
                .as_ref()
                .and_then(|a| vitals_runner::ios::bundle_id(a).ok())
        })
        .or_else(|| logs::static_bundle_id(project));
    IosApp { bundle_id, process }
}

fn booted_simulator(device: Option<&str>) -> Result<vitals_runner::ios::Simulator> {
    let sims = vitals_runner::ios::list_simulators().map_err(anyhow::Error::msg)?;
    let booted: Vec<_> = sims.into_iter().filter(|s| s.booted).collect();
    if let Some(d) = device {
        return booted
            .into_iter()
            .find(|s| s.name == d || s.udid == d)
            .ok_or_else(|| anyhow!("simulátor `{d}` neběží"));
    }
    booted
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("neběží žádný simulátor. Spusť aplikaci přes `vitals run ios`."))
}

fn ios_logs(project: &Project, a: &LogsArgs) -> Result<i32> {
    let sim = booted_simulator(a.device.as_deref())?;
    let app = ios_app(project, a.app.as_deref());
    let grep = grep_regex(a.grep.as_deref())?;
    let mut cmd = Command::new("xcrun");
    if a.console {
        let bundle = app
            .bundle_id
            .clone()
            .ok_or_else(|| anyhow!("nepodařilo se zjistit bundle ID, zadej ho přes --app"))?;
        eprintln!(
            "{} {} {}",
            style::bold("Výstup aplikace"),
            style::cyan(&bundle),
            style::dim(&format!(
                "na {} (aplikace se restartuje; Ctrl+C ukončí)",
                sim.name
            ))
        );
        cmd.args([
            "simctl",
            "launch",
            "--console-pty",
            "--terminate-running-process",
            &sim.udid,
            &bundle,
        ]);
    } else {
        let predicate = match (&app.process, &app.bundle_id) {
            (Some(p), Some(b)) => format!("process == \"{p}\" OR subsystem BEGINSWITH \"{b}\""),
            (Some(p), None) => format!("process == \"{p}\""),
            (None, Some(b)) => format!("subsystem BEGINSWITH \"{b}\""),
            (None, None) => {
                bail!("nepodařilo se zjistit název aplikace, zadej bundle ID přes --app")
            }
        };
        eprintln!(
            "{} {} {}",
            style::bold("Logy aplikace"),
            style::cyan(
                app.process
                    .as_deref()
                    .or(app.bundle_id.as_deref())
                    .unwrap_or("")
            ),
            style::dim(&format!(
                "na {} (Ctrl+C ukončí; println/print ukáže `--console`)",
                sim.name
            ))
        );
        let level = if a.level <= Level::Debug {
            "debug"
        } else {
            "info"
        };
        cmd.args([
            "simctl",
            "spawn",
            &sim.udid,
            "log",
            "stream",
            "--style",
            "compact",
            "--level",
            level,
            "--predicate",
            &predicate,
        ]);
    }
    let mut child = cmd
        .stdout(Stdio::piped())
        .spawn()
        .context("nejde spustit xcrun simctl")?;
    let stdout = child.stdout.take().context("xcrun bez výstupu")?;
    let mut crashes = 0;
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        if line.starts_with("Filtering the log data") || line.starts_with("Timestamp") {
            continue;
        }
        let level = logs::ios_log_level(&line).unwrap_or(Level::Info);
        let crash = logs::is_ios_crash_line(&line);
        if crash {
            crashes += 1;
        }
        if !crash && level < a.level {
            continue;
        }
        if let Some(re) = &grep {
            if !crash && !re.is_match(&line) {
                continue;
            }
        }
        if crash {
            println!("{}", style::bold(&style::red(&format!("💥 {line}"))));
        } else {
            println!("{}", paint_level(level, &line));
        }
    }
    let status = child.wait()?;
    if crashes > 0 {
        eprintln!(
            "{}",
            style::red("Aplikace spadla. Crash report ukáže `vitals crash ios`.")
        );
    }
    Ok(if status.success() { 0 } else { 1 })
}

pub fn crash(a: CrashArgs) -> Result<i32> {
    let project = Project::load(a.path)?;
    let config = Config::load(&project.root).context("chyba v konfiguraci")?;
    match choose_platform(&project, &config, a.platform)? {
        Platform::Android => android_crash(&project, &config, &a),
        Platform::Ios => {
            if let Some(code) =
                crate::ops::macos_required("`vitals crash ios` (crash reporty ze simulátoru)")
            {
                return Ok(code);
            }
            ios_crash(&project, &a)
        }
    }
}

fn android_crash(project: &Project, config: &Config, a: &CrashArgs) -> Result<i32> {
    let root = &project.root;
    let app_id = android_app_id(
        project,
        config,
        a.app.as_deref(),
        a.module.as_deref(),
        a.variant.as_deref(),
    )?;
    check_device(root, a.device.as_deref())?;
    let out = adb(root, a.device.as_deref())
        .args(["logcat", "-d", "-b", "crash", "-v", "threadtime"])
        .output()
        .context("nejde spustit adb logcat")?;
    let text = String::from_utf8_lossy(&out.stdout);
    let crashes = logs::parse_android_crashes(&text, &app_id);
    let shown: Vec<_> = if a.all {
        crashes.iter().collect()
    } else {
        crashes.last().into_iter().collect()
    };
    if a.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "app_id": app_id,
                "crashes": shown,
            }))?
        );
        return Ok(0);
    }
    if shown.is_empty() {
        println!(
            "Žádný pád aplikace {} v crash bufferu zařízení. Zařízení si pamatuje jen pády od posledního restartu a buffer má omezenou velikost.",
            style::cyan(&app_id)
        );
        return Ok(0);
    }
    let packages = logs::own_packages(project, &app_id);
    for c in &shown {
        println!(
            "{} {}  {}",
            style::red(&style::bold(if c.native {
                "💥 Nativní pád"
            } else {
                "💥 Pád"
            })),
            style::dim(&c.time),
            style::bold(&c.title)
        );
        for l in &c.lines {
            let t = l.trim_start();
            let painted = if logs::is_own_frame(l, &packages) {
                style::bold(l)
            } else if t.starts_with("at ") || t.starts_with('#') {
                style::dim(l)
            } else if t.starts_with("Caused by") {
                style::yellow(&style::bold(l))
            } else {
                l.to_string()
            };
            println!("  {painted}");
        }
        println!();
    }
    if !a.all && crashes.len() > 1 {
        println!(
            "{}",
            style::dim(&format!(
                "Starší pády ({}) ukáže `vitals crash android --all`.",
                crashes.len() - 1
            ))
        );
    }
    println!(
        "{}",
        style::dim("Tučně jsou řádky z tvého kódu. Živé logy: `vitals logs android`.")
    );
    Ok(0)
}

fn ios_crash(project: &Project, a: &CrashArgs) -> Result<i32> {
    let app = ios_app(project, a.app.as_deref());
    let dir = logs::diagnostic_reports_dir()
        .ok_or_else(|| anyhow!("nejde zjistit složku s crash reporty"))?;
    let mut own = logs::kmp_framework_names(project);
    own.extend(app.process.clone());
    let crashes = logs::ios_crashes(&dir, app.process.as_deref(), app.bundle_id.as_deref(), &own);
    let shown: Vec<_> = if a.all {
        crashes.iter().collect()
    } else {
        crashes.first().into_iter().collect()
    };
    if a.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "bundle_id": app.bundle_id,
                "crashes": shown,
            }))?
        );
        return Ok(0);
    }
    if shown.is_empty() {
        println!(
            "V {} není žádný crash report aplikace {}.",
            dir.display(),
            style::cyan(
                app.process
                    .as_deref()
                    .or(app.bundle_id.as_deref())
                    .unwrap_or("?")
            )
        );
        return Ok(0);
    }
    for c in &shown {
        println!(
            "{} {}  {}",
            style::red(&style::bold("💥 Pád")),
            style::dim(&c.time),
            style::bold(&c.exception)
        );
        if let Some(r) = &c.reason {
            println!("  {}", style::yellow(r));
        }
        for (i, f) in c.frames.iter().take(30).enumerate() {
            let line = format!("{i:>2}  {:<28} {}", f.image, f.symbol);
            println!(
                "  {}",
                if f.own {
                    style::bold(&line)
                } else {
                    style::dim(&line)
                }
            );
        }
        if c.frames.len() > 30 {
            println!(
                "  {}",
                style::dim(&format!("… a dalších {} rámců", c.frames.len() - 30))
            );
        }
        println!("  {}", style::dim(&c.file.display().to_string()));
        println!();
    }
    if !a.all && crashes.len() > 1 {
        println!(
            "{}",
            style::dim(&format!(
                "Starší pády ({}) ukáže `vitals crash ios --all`.",
                crashes.len() - 1
            ))
        );
    }
    println!(
        "{}",
        style::dim("Tučně jsou rámce z aplikace a KMP frameworku (kfun: = Kotlin).")
    );
    Ok(0)
}
