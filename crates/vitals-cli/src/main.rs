mod check;
mod style;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use vitals_core::{Area, Severity};

/// Vitals: kontrola zdraví a jednodušší build Kotlin Multiplatform projektů.
#[derive(Parser)]
#[command(name = "vitals", version, about, propagate_version = true)]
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
    };
    match result {
        Ok(code) => ExitCode::from(code as u8),
        Err(e) => {
            eprintln!("{} {e:#}", style::red("chyba:"));
            ExitCode::from(2)
        }
    }
}
