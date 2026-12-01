//! `vitals cache`: přehled cache na stroji a `vitals cache prune`.

use std::io::IsTerminal;
use std::path::Path;

use anyhow::Result;
use vitals_core::Project;
use vitals_runner::cache;
use vitals_runner::clean::human_size;

use crate::style;

pub fn overview(json: bool) -> Result<i32> {
    let entries = cache::overview();
    if json {
        println!("{}", serde_json::to_string_pretty(&entries)?);
        return Ok(0);
    }
    if entries.is_empty() {
        println!("Žádné cache vývojových nástrojů jsem nenašel.");
        return Ok(0);
    }
    let total: u64 = entries.iter().map(|e| e.bytes).sum();
    println!(
        "{} {}",
        style::bold("Cache vývojových nástrojů na tomto stroji:"),
        style::bold(&human_size(total))
    );
    let mut tool = "";
    for e in &entries {
        if e.tool != tool {
            tool = e.tool;
            println!();
            println!("{}", style::bold(tool));
        }
        println!(
            "  {:>8}  {:<18} {}",
            human_size(e.bytes),
            e.name,
            style::dim(&format!("{}  {}", e.note, e.path.display()))
        );
    }
    println!();
    println!(
        "{} smaže jen staré verze a opuštěné projekty, {} uklidí build a cache tohoto projektu.",
        style::bold("vitals cache prune"),
        style::bold("vitals clean")
    );
    Ok(0)
}

pub fn prune(path: &Path, days: u64, yes: bool, dry_run: bool, json: bool) -> Result<i32> {
    // Projekt je volitelný: chrání verze, které používá. Mimo projekt se nechrání nic navíc.
    let project = Project::load(path).ok();
    let plan = cache::plan_prune(project.as_ref(), days);
    if json {
        let apply = yes && !dry_run;
        let freed = if apply {
            cache::delete(&plan).map_err(anyhow::Error::msg)?
        } else {
            0
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "applied": apply,
                "bytes": plan.bytes(),
                "freed": freed,
                "items": plan.items,
                "kept": plan.kept,
            }))?
        );
        return Ok(0);
    }
    if plan.items.is_empty() {
        println!("Nic starého k úklidu (hranice {days} dní). Všechno ukáže `vitals cache`.");
        return Ok(0);
    }
    println!(
        "{} {}:",
        style::bold("vitals cache prune uvolní"),
        style::bold(&human_size(plan.bytes()))
    );
    for i in &plan.items {
        println!("  {:>8}  {}", human_size(i.bytes), i.reason);
        println!("  {:>8}  {}", "", style::dim(&i.path.display().to_string()));
    }
    for k in &plan.kept {
        println!("  {}  {}", style::green("nechávám"), k);
    }
    println!();
    if dry_run {
        println!("Nic jsem nesmazal (--dry-run).");
        return Ok(0);
    }
    if !yes {
        if !std::io::stdin().is_terminal() {
            println!("Nic jsem nesmazal. Bez terminálu potvrď mazání přepínačem --yes.");
            return Ok(1);
        }
        if !crate::ops::confirm("Smazat?") {
            println!("Nic jsem nesmazal.");
            return Ok(0);
        }
    }
    let freed = cache::delete(&plan).map_err(anyhow::Error::msg)?;
    println!("{} Uvolněno {}.", style::green("✓"), human_size(freed));
    Ok(0)
}
