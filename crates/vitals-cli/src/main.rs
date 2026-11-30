mod build;
mod check;
mod lint;
mod ops;
mod style;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};
use vitals_core::{Area, Severity};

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
    /// Zkontroluje zdraví projektu a vypíše nálezy se skóre.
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
    },
    /// Vypíše všechna pravidla.
    Rules {
        #[arg(long)]
        json: bool,
    },
    /// Sestaví a spustí aplikaci (android, ios, desktop, web).
    Run {
        #[arg(value_enum)]
        target: RunTargetArg,
        /// Modul aplikace (např. :composeApp). Výchozí se zjistí z projektu nebo z vitals.toml.
        #[arg(long, short)]
        module: Option<String>,
        /// Release varianta.
        #[arg(long)]
        release: bool,
        /// iOS: simulátor (název nebo UDID). Výchozí je běžící iPhone, jinak nejnovější.
        #[arg(long)]
        simulator: Option<String>,
        /// iOS: Xcode schéma. Výchozí je název Xcode projektu.
        #[arg(long)]
        scheme: Option<String>,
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
    /// Ukáže běžící Gradle a Kotlin daemony, `daemons stop` je zastaví.
    Daemons {
        #[command(subcommand)]
        action: Option<DaemonsAction>,
        #[arg(long)]
        json: bool,
    },
    /// Úklid buildu a cache. Bez úrovně jen ukáže, kolik která uvolní.
    Clean {
        /// project, build-dirs, konan nebo gradle-cache.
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
        } => check::run(check::CheckArgs {
            path: &cli.project,
            json,
            areas,
            fail_on,
            fast,
        }),
        Command::Rules { json } => {
            check::list_rules(json);
            Ok(0)
        }
        Command::Run {
            target: RunTargetArg::Ios,
            release,
            simulator,
            scheme,
            exec,
            ..
        } => ops::run_ios(
            &cli.project,
            ops::IosArgs {
                scheme: scheme.as_deref(),
                simulator: simulator.as_deref(),
                release,
                verbose: exec.verbose,
                no_check: exec.no_check,
            },
        ),
        Command::Run {
            target,
            module,
            release,
            exec,
            ..
        } => run_app(&cli.project, target, module.as_deref(), release, exec),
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
            exec,
        } => build::load(&cli.project).and_then(|(p, c)| {
            if !p.is_gradle() {
                return ops::xcode(
                    &cli.project,
                    vitals_runner::ios::XcodeAction::Build,
                    ops::IosArgs {
                        scheme: scheme.as_deref(),
                        simulator: None,
                        release,
                        verbose: exec.verbose,
                        no_check: exec.no_check,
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

fn run_app(
    path: &std::path::Path,
    target: RunTargetArg,
    module: Option<&str>,
    release: bool,
    exec: ExecArgs,
) -> anyhow::Result<i32> {
    use vitals_runner::RunTarget;
    let target = match target {
        RunTargetArg::Android => RunTarget::Android,
        RunTargetArg::Desktop => RunTarget::Desktop,
        RunTargetArg::Web => RunTarget::Web,
        RunTargetArg::Ios => unreachable!("run ios má vlastní větev"),
    };
    let (project, config) = build::load(path)?;
    if !project.is_gradle() {
        anyhow::bail!(
            "projekt ({}) nemá Gradle, `vitals run {}` tu nejde. Aplikaci spustíš přes `vitals run ios`.",
            project.kind.label(),
            match target {
                RunTarget::Android => "android",
                RunTarget::Desktop => "desktop",
                RunTarget::Web => "web",
            }
        );
    }
    let plan = vitals_runner::plan_run(&project, &config, target, module, release)?;
    build::install_ctrlc();
    build::execute(&project, &config, plan, &exec.into_options())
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
                simulator: o.simulator,
                release: false,
                verbose: exec.verbose,
                no_check: exec.no_check,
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
