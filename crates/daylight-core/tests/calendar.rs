//! Calendar projection (B5b, 2026-11-28): the crate's dialect drives the
//! calendar too, replacing the TypeScript per-day rule matcher.
use daylight_core::day::{CalendarReason, Source, project_calendar};
use daylight_core::document::Document;
use daylight_core::habits::parse_day;

fn day(text: &str) -> chrono::NaiveDate {
    parse_day(text).unwrap()
}

fn titles_on(days: &[daylight_core::day::CalendarDay], date: &str) -> Vec<String> {
    days.iter()
        .find(|d| d.day == day(date))
        .unwrap()
        .entries
        .iter()
        .map(|e| {
            format!(
                "{}{}{}",
                e.title,
                e.instance_date.map(|d| format!("@{d}")).unwrap_or_default(),
                if e.completed { "✓" } else { "" }
            )
        })
        .collect()
}

#[test]
fn rule_days_moves_skips_completion_and_one_offs() {
    let docs = [
        (
            "Gym.md",
            "---\ntags: [task]\nstatus: open\nrecurrence: DTSTART:20261102;FREQ=WEEKLY;BYDAY=MO,WE\ncomplete_instances: [2026-11-02]\nskipped_instances: [2026-11-09]\nrescheduled_instances: {2026-11-04: 2026-11-05}\n---\n",
        ),
        (
            "Bill.md",
            "---\ntags: [task]\nstatus: open\nscheduled: 2026-11-03\ndue: 2026-11-06\ntimeEntries: [{date: 2026-11-03, minutes: 25}, {date: 2026-11-03, minutes: 5}, {date: 2026-10-01, minutes: 90}]\n---\n",
        ),
        // Weekly without BYDAY: the crate falls back to DTSTART's weekday (Tue).
        (
            "Bins.md",
            "---\ntags: [task]\nstatus: open\nrecurrence: DTSTART:20261103;FREQ=WEEKLY\n---\n",
        ),
        ("Notes.md", "---\ntitle: not a task\n---\n"),
    ];
    let parsed: Vec<_> = docs
        .iter()
        .map(|(n, raw)| (*n, Document::parse(*raw).unwrap()))
        .collect();
    let sources: Vec<_> = parsed
        .iter()
        .map(|(n, d)| Source {
            id: n,
            filename: n,
            document: d,
        })
        .collect();
    let days = project_calendar(
        &sources,
        day("2026-11-02"),
        day("2026-11-10"),
        day("2026-11-02"),
    )
    .unwrap();
    assert_eq!(days.len(), 9);
    assert_eq!(titles_on(&days, "2026-11-02"), ["Gym@2026-11-02✓"]);
    assert_eq!(titles_on(&days, "2026-11-03"), ["Bill", "Bins@2026-11-03"]);
    assert!(titles_on(&days, "2026-11-04").is_empty(), "moved away");
    assert_eq!(
        titles_on(&days, "2026-11-05"),
        ["Gym@2026-11-04"],
        "move target keeps identity"
    );
    assert_eq!(titles_on(&days, "2026-11-06"), ["Bill"]);
    let bill = &days[4].entries[0];
    assert_eq!(bill.reason, CalendarReason::Due);
    // Badge minutes are that day's sessions only, never the lifetime total (120).
    assert_eq!(bill.minutes, 0, "nothing logged on the due day");
    let bill_scheduled = days[1].entries.iter().find(|e| e.title == "Bill").unwrap();
    assert_eq!(bill_scheduled.minutes, 30);
    assert!(titles_on(&days, "2026-11-09").is_empty(), "skipped");
    assert_eq!(titles_on(&days, "2026-11-10"), ["Bins@2026-11-10"]);

    // Seen from 11-05: a past rule day nobody did (Bins 11-03) is not invented,
    // while past history (Gym completed 11-02, moved 11-04 → 11-05) stays.
    let later = project_calendar(
        &sources,
        day("2026-11-02"),
        day("2026-11-10"),
        day("2026-11-05"),
    )
    .unwrap();
    assert_eq!(titles_on(&later, "2026-11-02"), ["Gym@2026-11-02✓"]);
    assert_eq!(titles_on(&later, "2026-11-03"), ["Bill"]);
    assert_eq!(titles_on(&later, "2026-11-05"), ["Gym@2026-11-04"]);
    assert_eq!(titles_on(&later, "2026-11-10"), ["Bins@2026-11-10"]);

    let today = day("2026-11-02");
    assert!(project_calendar(&sources, day("2026-11-10"), day("2026-11-02"), today).is_err());
    assert!(project_calendar(&sources, day("2026-01-01"), day("2026-12-31"), today).is_err());
}
