use daylight_core::habits::*;
use std::collections::{BTreeMap, BTreeSet};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let today = parse_day("2026-11-23")?;
    let yesterday = parse_day("2026-11-22")?;
    let limit = Habit {
        kind: HabitKind::Limit { goal: 5.0 },
        recurring: true,
        starts_on: Some(yesterday),
        target_days_per_week: None,
        complete_instances: BTreeSet::new(),
        habit_entries: BTreeMap::from([(yesterday, 0.0)]),
    };
    let period = range_for(RangePreset::Week, today, std::slice::from_ref(&limit))?;
    println!("DayLight core · synthetic limit habit · goal ≤ 5");
    println!("Stats: {} through {}", period.start(), period.end());
    for date in [yesterday, today] {
        let p = limit.project(date, period)?;
        let value = p
            .value
            .map(|v| v.to_string())
            .unwrap_or_else(|| "not recorded".into());
        println!(
            "{}: {} · {}",
            p.day,
            value,
            if p.completed { "met" } else { "not met" }
        );
        println!(
            "  {} / {} eligible days · {:.0}% · {}",
            p.stats.completed_days,
            p.stats.eligible_days,
            p.stats.rate * 100.0,
            match p.stats.band {
                CompletionBand::Success => "high completion",
                CompletionBand::Warning => "moderate completion",
                CompletionBand::Error => "low completion",
            }
        );
    }
    println!("Read-only example; no vault opened or changed.");
    Ok(())
}
