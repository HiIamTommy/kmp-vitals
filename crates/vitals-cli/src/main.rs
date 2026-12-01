mod build;
mod cache;
mod check;
mod ci;
mod deps;
mod devices;
mod fix;
mod lint;
mod logs;
mod ops;
mod profile;
mod run;
mod style;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};
use vitals_core::{Area, Severity};
use vitals_runner::tasks::AppTarget;

/// Vitals: kontrola zdraví a jednodušší build Kotlin Multiplatform, Android a iOS projektů.
#[derive(Parser)]
#[command(name = "vitals", version, about)]
struct Cli {
    /// Složka projektu (výchozí je aktuální složka).
    #[arg(short = 'C', long = "project", global = true, default_value = ".")]
    project: PathBuf,

    /// Bez barev.
    #[arg(long, global = true)]
    no_color: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Zkontroluje zdraví projektu a vypíše nálezy se skóre. S --fix je rovnou opraví.
    ///
    /// `--fix` opraví nálezy, u kterých je jedna bezpečná úprava (gradle.properties, jcenter(),
    /// sjednocení verzí, bitcode, .gitignore, Info.plist). Před zápisem ukáže změny a zeptá se.
    #[command(visible_alias = "doctor")]
    Check {
        /// Výstup jako JSON.
        #[arg(long)]
        json: bool,
        /// Jen vybrané oblasti (build, deps, ...). Lze opakovat nebo oddělit čárkou.
        #[arg(long = "area", value_delimiter = ',', value_parser = parse_area)]
        areas: Vec<Area>,
        /// Od jaké závažnosti vrátit nenulový exit code (pro CI).
        #[arg(long, default_value = "error", value_parser = parse_severity)]
        fail_on: Severity,
        /// Jen rychlá pravidla (statické soubory).
        #[arg(long)]
        fast: bool,
        /// Opravit nálezy, které jde opravit automaticky (před zápisem ukáže změny).
        #[arg(long)]
        fix: bool,
        /// S --fix: jen ukázat změny, nic nezapisovat.
        #[arg(long, requires = "fix")]
        dry_run: bool,
        /// S --fix: zapsat bez potvrzení.
        #[arg(long, short, requires = "fix")]
        yes: bool,
    },
    /// Vypíše všechna pravidla.
    Rules {
        #[arg(long)]
        json: bool,
    },
    /// Sestaví a spustí aplikaci. Bez platformy pozná typ projektu sám.
    ///
    /// Spouští debug (Android debug varianta, iOS konfigurace z Run akce schématu, tj. Debug)
    /// a vypíše, jaké další varianty, schémata a konfigurace projekt má. V KMP projektu
    /// s Androidem i iOS spustí Android, jinou výchozí platformu nastavíš ve vitals.toml
    /// (`[run] target = "ios"`).
    Run {
        #[arg(value_enum)]
        target: Option<RunTargetArg>,
        /// Modul aplikace (např. :composeApp). Výchozí se zjistí z projektu nebo z vitals.toml.
        #[arg(long, short)]
        module: Option<String>,
        /// Release (Android release varianta, iOS konfigurace Release).
        #[arg(long)]
        release: bool,
        /// Android: build varianta (např. freeDebug nebo jen build typ staging).
        #[arg(long)]
        variant: Option<String>,
        /// iOS: Xcode schéma. Výchozí je název Xcode projektu.
        #[arg(long)]
        scheme: Option<String>,
        /// iOS: build konfigurace (Debug, Release, Staging, ...).
        #[arg(long)]
        configuration: Option<String>,
        /// iOS: simulátor (název nebo UDID). Výchozí je běžící iPhone, jinak nejnovější.
        #[arg(long)]
        simulator: Option<String>,
        /// Zařízení, emulátor nebo simulátor (název, serial nebo UDID, viz `vitals devices`).
        /// Vypnutý emulátor nastartuje, podle zařízení pozná i platformu.
        #[arg(long, short)]
        device: Option<String>,
        /// Jen vypsat, co jde spustit (platformy, varianty, schémata, konfigurace), a nic nespouštět.
        #[arg(long)]
        list: bool,
        #[command(flatten)]
        exec: ExecArgs,
    },
    /// Spustí testy. Bez argumentu rychlé testy commonTest na JVM, v čistém Android projektu
    /// unit testy (testDebugUnitTest), v čistém iOS projektu `xcodebuild test` (jen macOS).
    Test {
        #[arg(value_enum)]
        target: Option<TestTargetArg>,
        /// Testy pro všechny targety (stejné jako `vitals test all`).
        #[arg(long)]
        all: bool,
        #[arg(long, short)]
        module: Option<String>,
        /// iOS: Xcode schéma. Výchozí je název Xcode projektu.
        #[arg(long)]
        scheme: Option<String>,
        /// iOS: simulátor (název nebo UDID).
        #[arg(long)]
        simulator: Option<String>,
        #[command(flatten)]
        exec: ExecArgs,
    },
    /// Sestaví všechny targety (`assemble`), s --release jen release varianty.
    /// V čistém iOS projektu `xcodebuild build` pro simulátor (jen macOS).
    Build {
        #[arg(long)]
        release: bool,
        /// iOS: Xcode schéma. Výchozí je název Xcode projektu.
        #[arg(long)]
        scheme: Option<String>,
        /// Změřit tasky: nejpomalejší tasky, čas podle druhu práce a rady, jak build zrychlit.
        #[arg(long)]
        profile: bool,
        /// S --profile: kolik nejpomalejších tasků ukázat.
        #[arg(long, default_value_t = 10, requires = "profile")]
        top: usize,
        #[command(flatten)]
        exec: ExecArgs,
    },
    /// Spustí lintery projektu. Bez platformy kontroluje Android i iOS.
    ///
    /// android: Android Lint, ios: SwiftLint. detekt, ktlint a Spotless kontrolují sdílený
    /// Kotlin, takže běží pro obě platformy.
    Lint {
        #[arg(value_enum)]
        platform: Option<LintPlatformArg>,
        /// Opravit, co jde opravit automaticky (lintFix, ktlintFormat, spotlessApply, swiftlint --fix).
        #[arg(long)]
        fix: bool,
        /// Výstup jako JSON (pro CI).
        #[arg(long)]
        json: bool,
        /// Vypsat všechny nálezy (bez limitu) a celý výstup Gradle.
        #[arg(long, short)]
        verbose: bool,
        /// Další argumenty pro Gradle za `--`.
        #[arg(last = true)]
        extra: Vec<String>,
    },
    /// Android zařízení a emulátory, iOS simulátory a připojené iPhony (iOS jen na macOS).
    Devices {
        #[command(subcommand)]
        action: Option<DevicesAction>,
        /// Ukázat i všechny vypnuté simulátory.
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Ukáže zastaralé knihovny, pluginy, Gradle a iOS závislosti, s --update je aktualizuje.
    ///
    /// Čte version catalog, build skripty, Gradle wrapper, Package.resolved a Podfile.lock.
    /// Nové verze hledá v Google Maven, Maven Central a Gradle Plugin Portal (jiné repozitáře:
    /// `[deps] repositories` ve vitals.toml). Hlídá kompatibilitu Kotlin ↔ KSP ↔ Compose
    /// compiler a AGP ↔ Gradle.
    Deps {
        /// Aktualizovat zastaralé položky (všechny, nebo jen vyjmenované: `--update kotlin ktor`).
        #[arg(long, num_args = 0.., value_name = "NÁZEV")]
        update: Option<Vec<String>>,
        /// Jen minor a patch verze (bez přechodu na novou major verzi).
        #[arg(long)]
        no_major: bool,
        /// Ukázat i aktuální položky.
        #[arg(long)]
        all: bool,
        /// S --update: zapsat bez potvrzení.
        #[arg(long, short)]
        yes: bool,
        /// S --update: jen ukázat změny.
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        json: bool,
        /// Nepoužít uložené verze (cache platí 6 hodin).
        #[arg(long)]
        refresh: bool,
    },
    /// Vygeneruje CI konfiguraci podle projektu: `.gitlab-ci.yml`, s --github workflow
    /// pro GitHub Actions.
    ///
    /// Joby volají Vitals: check, lint, testy a build. Android a Gradle běží na Linuxu
    /// (image s Android SDK), iOS na macOS runneru, SwiftLint v Linux kontejneru.
    /// Existující soubor nepřepíše bez ukázání rozdílu a potvrzení.
    Ci {
        /// GitHub Actions (`.github/workflows/vitals.yml`) místo GitLab CI.
        #[arg(long)]
        github: bool,
        /// Jen vypsat konfiguraci na výstup, nic nezapisovat.
        #[arg(long, conflicts_with_all = ["dry_run", "yes"])]
        print: bool,
        /// Ukázat rozdíl proti existujícímu souboru, nic nezapisovat.
        #[arg(long)]
        dry_run: bool,
        /// Přepsat existující soubor bez potvrzení.
        #[arg(long, short)]
        yes: bool,
    },
    /// Živé logy jen tvé aplikace (Android: logcat, iOS: simulátor), pády zvýrazní.
    ///
    /// Android filtruje logcat podle PID aplikace a hlídá ho i po restartu. iOS (jen macOS)
    /// čte `log stream` ze spuštěného simulátoru, `--console` ukáže i println/print.
    Logs {
        #[arg(value_enum)]
        platform: Option<LogsPlatformArg>,
        /// applicationId (Android) nebo bundle ID (iOS). Výchozí se zjistí z projektu.
        #[arg(long)]
        app: Option<String>,
        /// Zařízení: Android serial (adb devices), iOS název nebo UDID simulátoru.
        #[arg(long, short)]
        device: Option<String>,
        /// Android: modul aplikace.
        #[arg(long, short)]
        module: Option<String>,
        /// Android: build varianta (kvůli applicationId se suffixem).
        #[arg(long)]
        variant: Option<String>,
        /// Nejnižší úroveň (v, d, i, w, e).
        #[arg(long, short, default_value = "v", value_parser = parse_level)]
        level: vitals_runner::logs::Level,
        /// Jen řádky odpovídající regexu (tag i zpráva, bez ohledu na velikost písmen).
        #[arg(long, short)]
        grep: Option<String>,
        /// Android: před výpisem smazat logcat.
        #[arg(long)]
        clear: bool,
        /// iOS: restartovat aplikaci a ukázat její stdout/stderr (println, print, Kotlin výjimky).
        #[arg(long)]
        console: bool,
    },
    /// Ukáže poslední pád aplikace se stack trace (Android: crash buffer, iOS: crash report).
    Crash {
        #[arg(value_enum)]
        platform: Option<LogsPlatformArg>,
        #[arg(long)]
        app: Option<String>,
        #[arg(long, short)]
        device: Option<String>,
        #[arg(long, short)]
        module: Option<String>,
        #[arg(long)]
        variant: Option<String>,
        /// Všechny zapamatované pády, ne jen poslední.
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Ukáže běžící Gradle a Kotlin daemony, `daemons stop` je zastaví.
    Daemons {
        #[command(subcommand)]
        action: Option<DaemonsAction>,
        #[arg(long)]
        json: bool,
    },
    /// Úklid buildu a cache. Bez úrovně jen ukáže, kolik která uvolní.
    Clean {
        /// project, build-dirs, konan, gradle-cache, derived-data, spm-cache nebo all (všechno).
        #[arg(value_parser = parse_clean_level)]
        level: Option<vitals_runner::clean::CleanLevel>,
        /// Smazat bez potvrzení.
        #[arg(long, short)]
        yes: bool,
        #[arg(long)]
        json: bool,
        #[arg(long, short)]
        verbose: bool,
    },
    /// Přehled cache Gradle, Kotlin/Native, Androidu a Xcode na stroji a kolik zabírají.
    ///
    /// `vitals cache prune` smaže jen staré verze Gradle a Kotlin/Native, DerivedData
    /// projektů, které už neexistují nebo se dlouho neotevřely, a staré iOS DeviceSupport.
    Cache {
        #[command(subcommand)]
        action: Option<CacheAction>,
        #[arg(long)]
        json: bool,
    },
    /// Pošle libovolné argumenty přímo do ./gradlew (s čitelným výstupem a logem).
    Gradle {
        /// Argumenty pro Gradle, např. `vitals gradle :shared:dependencies`.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        args: Vec<String>,
        /// Ukázat celý výstup Gradle (musí být před argumenty pro Gradle).
        #[arg(long)]
        verbose: bool,
    },
}

#[derive(Subcommand)]
enum DaemonsAction {
    /// Zastaví daemony přes gradlew --stop.
    Stop {
        /// Ukončí i daemony jiných verzí Gradle a Kotlin daemony.
        #[arg(long)]
        all: bool,
    },
}

#[derive(Subcommand)]
enum DevicesAction {
    /// Nastartuje emulátor nebo simulátor a počká, až naběhne.
    Boot {
        /// Název nebo id (viz `vitals devices`).
        name: String,
    },
}

#[derive(Subcommand)]
enum CacheAction {
    /// Smaže staré a nepoužívané verze (verze aktuálního projektu nechá).
    Prune {
        /// Za kolik dní bez použití je verze stará.
        #[arg(long, default_value_t = 30)]
        days: u64,
        /// Smazat bez potvrzení.
        #[arg(long, short)]
        yes: bool,
        /// Jen ukázat, co by se smazalo.
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        json: bool,
    },
}

fn parse_clean_level(s: &str) -> Result<vitals_runner::clean::CleanLevel, String> {
    s.parse()
}

#[derive(Args)]
struct ExecArgs {
    /// Ukázat celý výstup Gradle.
    #[arg(long, short)]
    verbose: bool,
    /// Nespouštět rychlou kontrolu projektu před buildem.
    #[arg(long)]
    no_check: bool,
    /// Další argumenty pro Gradle za `--`.
    #[arg(last = true)]
    extra: Vec<String>,
}

impl ExecArgs {
    fn into_options(self) -> build::ExecOptions {
        build::ExecOptions {
            verbose: self.verbose,
            no_check: self.no_check,
            extra: self.extra,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum RunTargetArg {
    Android,
    Ios,
    Desktop,
    Web,
}

#[derive(Clone, Copy, ValueEnum)]
enum LogsPlatformArg {
    Android,
    Ios,
}

impl LogsPlatformArg {
    fn into_platform(self) -> logs::Platform {
        match self {
            LogsPlatformArg::Android => logs::Platform::Android,
            LogsPlatformArg::Ios => logs::Platform::Ios,
        }
    }
}

fn parse_level(s: &str) -> Result<vitals_runner::logs::Level, String> {
    vitals_runner::logs::Level::parse(s)
}

#[derive(Clone, Copy, ValueEnum)]
enum LintPlatformArg {
    Android,
    Ios,
}

#[derive(Clone, Copy, ValueEnum)]
enum TestTargetArg {
    Android,
    Ios,
    All,
}

fn parse_area(s: &str) -> Result<Area, String> {
    s.parse()
}

fn parse_severity(s: &str) -> Result<Severity, String> {
    s.parse()
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    style::init(cli.no_color);
    let result = match cli.command {
        Command::Check {
            json,
            areas,
            fail_on,
            fast,
            fix,
            dry_run,
            yes,
        } => check::run(check::CheckArgs {
            path: &cli.project,
            json,
            areas,
            fail_on,
            fast,
            fix: fix.then_some(check::FixMode { dry_run, yes }),
        }),
        Command::Rules { json } => {
            check::list_rules(json);
            Ok(0)
        }
        Command::Run {
            target,
            module,
            release,
            variant,
            scheme,
            configuration,
            simulator,
            device,
            list,
            exec,
        } => run::run(
            &cli.project,
            run::RunArgs {
                target: target.map(|t| match t {
                    RunTargetArg::Android => AppTarget::Android,
                    RunTargetArg::Ios => AppTarget::Ios,
                    RunTargetArg::Desktop => AppTarget::Desktop,
                    RunTargetArg::Web => AppTarget::Web,
                }),
                module: module.as_deref(),
                release,
                variant: variant.as_deref(),
                scheme: scheme.as_deref(),
                configuration: configuration.as_deref(),
                simulator: simulator.as_deref(),
                device: device.as_deref(),
                list,
                exec: exec.into_options(),
            },
        ),
        Command::Lint {
            platform,
            fix,
            json,
            verbose,
            extra,
        } => lint::run(lint::LintArgs {
            path: &cli.project,
            scope: match platform {
                Some(LintPlatformArg::Android) => vitals_runner::lint::LintScope::Android,
                Some(LintPlatformArg::Ios) => vitals_runner::lint::LintScope::Ios,
                None => vitals_runner::lint::LintScope::All,
            },
            fix,
            json,
            verbose,
            extra,
        }),
        Command::Devices { action, all, json } => match action {
            None => devices::list(&cli.project, json, all),
            Some(DevicesAction::Boot { name }) => devices::boot(&cli.project, &name),
        },
        Command::Deps {
            update,
            no_major,
            all,
            yes,
            dry_run,
            json,
            refresh,
        } => deps::run(deps::DepsArgs {
            path: &cli.project,
            update,
            no_major,
            all,
            yes,
            dry_run,
            json,
            refresh,
        }),
        Command::Ci {
            github,
            print,
            dry_run,
            yes,
        } => ci::run(ci::CiArgs {
            path: &cli.project,
            github,
            print,
            dry_run,
            yes,
        }),
        Command::Logs {
            platform,
            app,
            device,
            module,
            variant,
            level,
            grep,
            clear,
            console,
        } => logs::logs(logs::LogsArgs {
            path: &cli.project,
            platform: platform.map(LogsPlatformArg::into_platform),
            app,
            device,
            module,
            variant,
            level,
            grep,
            clear,
            console,
        }),
        Command::Crash {
            platform,
            app,
            device,
            module,
            variant,
            all,
            json,
        } => logs::crash(logs::CrashArgs {
            path: &cli.project,
            platform: platform.map(LogsPlatformArg::into_platform),
            app,
            device,
            module,
            variant,
            all,
            json,
        }),
        Command::Daemons { action, json } => match action {
            None => ops::daemons(&cli.project, false, false, json),
            Some(DaemonsAction::Stop { all }) => ops::daemons(&cli.project, true, all, json),
        },
        Command::Clean {
            level,
            yes,
            json,
            verbose,
        } => ops::clean(&cli.project, level, yes, json, verbose),
        Command::Test {
            target,
            all,
            module,
            scheme,
            simulator,
            exec,
        } => run_tests(
            &cli.project,
            TestOptions {
                target,
                all,
                module: module.as_deref(),
                scheme: scheme.as_deref(),
                simulator: simulator.as_deref(),
            },
            exec,
        ),
        Command::Build {
            release,
            scheme,
            profile,
            top,
            exec,
        } => build::load(&cli.project).and_then(|(p, c)| {
            if profile && !p.is_gradle() {
                anyhow::bail!("--profile měří Gradle tasky, čistý iOS projekt Gradle nemá. V Xcode použij Product → Perform Action → Build with Timing Summary.");
            }
            if profile {
                build::install_ctrlc();
                return crate::profile::run(
                    &p,
                    &c,
                    vitals_runner::plan_build(release),
                    &exec.into_options(),
                    top,
                );
            }
            if !p.is_gradle() {
                return ops::xcode(
                    &cli.project,
                    vitals_runner::ios::XcodeAction::Build,
                    ops::IosArgs {
                        scheme: scheme.as_deref(),
                        configuration: None,
                        simulator: None,
                        release,
                        verbose: exec.verbose,
                        no_check: exec.no_check,
                        run_command: None,
                    },
                );
            }
            build::install_ctrlc();
            build::execute(
                &p,
                &c,
                vitals_runner::plan_build(release),
                &exec.into_options(),
            )
        }),
        Command::Cache { action, json } => match action {
            None => cache::overview(json),
            Some(CacheAction::Prune {
                days,
                yes,
                dry_run,
                json: j,
            }) => cache::prune(&cli.project, days, yes, dry_run, json || j),
        },
        Command::Gradle { args, verbose } => vitals_core::Project::find_root(&cli.project)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "v {} ani výš není settings.gradle(.kts), nejde o Gradle projekt",
                    cli.project.display()
                )
            })
            .and_then(|root| {
                build::install_ctrlc();
                build::run_and_report(&root, &args, "gradle", verbose)
            }),
    };
    match result {
        Ok(code) => ExitCode::from(code as u8),
        Err(e) => {
            eprintln!("{} {e:#}", style::red("chyba:"));
            ExitCode::from(2)
        }
    }
}

struct TestOptions<'a> {
    target: Option<TestTargetArg>,
    all: bool,
    module: Option<&'a str>,
    scheme: Option<&'a str>,
    simulator: Option<&'a str>,
}

fn run_tests(path: &std::path::Path, o: TestOptions, exec: ExecArgs) -> anyhow::Result<i32> {
    use vitals_runner::TestTarget;
    let (project, config) = build::load(path)?;
    if !project.is_gradle() {
        if matches!(o.target, Some(TestTargetArg::Android)) {
            anyhow::bail!(
                "projekt ({}) nemá Android část, testy pro Android tu nejsou",
                project.kind.label()
            );
        }
        return ops::xcode(
            path,
            vitals_runner::ios::XcodeAction::Test,
            ops::IosArgs {
                scheme: o.scheme,
                configuration: None,
                simulator: o.simulator,
                release: false,
                verbose: exec.verbose,
                no_check: exec.no_check,
                run_command: None,
            },
        );
    }
    let target = match (o.target, o.all) {
        (_, true) | (Some(TestTargetArg::All), _) => TestTarget::All,
        (Some(TestTargetArg::Android), _) => TestTarget::Android,
        (Some(TestTargetArg::Ios), _) => {
            // Bez iOS části vrátí srozumitelnou chybu plan_test.
            if project.has_ios() {
                if let Some(code) =
                    ops::macos_required("`vitals test ios` (testy na iOS simulátoru)")
                {
                    return Ok(code);
                }
            }
            TestTarget::Ios
        }
        (None, false) => TestTarget::Default,
    };
    let plan = vitals_runner::plan_test(&project, &config, target, o.module)?;
    build::install_ctrlc();
    build::execute(&project, &config, plan, &exec.into_options())
}
