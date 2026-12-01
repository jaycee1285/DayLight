//! One-time `context.md` migration (CRATE-TASKBOARD C12): rewrite legacy
//! `## MM-DD` headings as `## YYYY-MM-DD`. Year rule (John, 2026-11-27): a key on
//! or before today's month-day is this year, otherwise last year. Only heading
//! lines change. Dry run by default; `--write` commits with a verified recovery
//! copy in `<dir>/.daylight-recovery/`.
//!
//!   cargo run --features filesystem --example migrate_context -- <data-dir> <today YYYY-MM-DD> [--write]
use daylight_core::context::migrate_legacy;
use daylight_core::habits::parse_day;
use daylight_core::storage::filesystem::FilesystemStorage;
use daylight_core::storage::{DocumentStorage, commit_text};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(dir), Some(today)) = (args.first(), args.get(1)) else {
        eprintln!("usage: migrate_context <data-dir> <today YYYY-MM-DD> [--write]");
        std::process::exit(2);
    };
    let write = args.iter().any(|arg| arg == "--write");
    let today = parse_day(today).expect("today must be YYYY-MM-DD");
    let mut storage = FilesystemStorage::open(dir).expect("data dir must exist");
    let Some(bytes) = storage.read("context.md").expect("readable context.md") else {
        println!("No context.md in {dir}; nothing to migrate.");
        return;
    };
    let raw = String::from_utf8(bytes).expect("context.md is UTF-8");
    let (migrated, changed) = migrate_legacy(&raw, today);
    let before: Vec<_> = raw.lines().filter(|line| line.starts_with("## ")).collect();
    let after: Vec<_> = migrated
        .lines()
        .filter(|line| line.starts_with("## "))
        .collect();
    for (old, new) in before.iter().zip(&after) {
        if old != new {
            println!("{old}  ->  {new}");
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for heading in &after {
        if !seen.insert(*heading) {
            println!("WARNING: two sections now share {heading}; both kept, merge by hand");
        }
    }
    println!("{changed} heading(s) to rewrite; body bytes unchanged.");
    if changed == 0 || !write {
        if changed > 0 {
            println!("Dry run. Re-run with --write to apply.");
        }
        return;
    }
    commit_text(
        &mut storage,
        "context.md",
        Some(raw.as_bytes()),
        migrated.as_bytes(),
    )
    .expect("verified commit");
    println!("Written. Recovery copy is in {dir}/.daylight-recovery/");
}
