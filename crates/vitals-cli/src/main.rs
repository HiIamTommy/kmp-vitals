use clap::Parser;

/// Vitals: kontrola zdraví a jednodušší build Kotlin Multiplatform projektů.
#[derive(Parser)]
#[command(name = "vitals", version, about)]
struct Cli {}

fn main() {
    let _cli = Cli::parse();
    println!("vitals {}", vitals_core::VERSION);
}
