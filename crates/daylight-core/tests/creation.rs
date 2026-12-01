use daylight_core::commands::{Change, Command, CommandError, TaskEdit, prepare};
use daylight_core::creation::{self, HabitDraft, Priority, TaskDraft};
use daylight_core::day::{self, Source};
use daylight_core::document::{Document, Value};
use daylight_core::habits::{HabitKind, parse_day};
use daylight_core::recurrence::Rule;
use std::collections::BTreeSet;

const STAMP: &str = "2026-11-24T12:00:00-05:00";
fn date(text: &str) -> chrono::NaiveDate {
    parse_day(text).unwrap()
}
fn source() -> Document {
    Document::parse(include_str!("fixtures/preserved.md")).unwrap()
}

#[test]
fn new_task_has_explicit_timestamps_role_and_exact_body() {
    let draft = TaskDraft {
        body: "  Notes\r\n\r\n".into(),
        ..Default::default()
    };
    let created =
        creation::task(" Read 12 chapters.MD ", &draft, date("2026-11-24"), STAMP).unwrap();
    assert_eq!(created.filename, "Read 12 chapters.md");
    assert_eq!(created.document.body(), draft.body);
    assert_eq!(
        created.document.value("dateCreated"),
        Some(&Value::String(STAMP.into()))
    );
    assert_eq!(
        created.document.value("dateModified"),
        created.document.value("dateCreated")
    );
    assert_eq!(created.document.value("scheduled"), None);
    assert_eq!(
        created.document.value("tags").unwrap().as_vec().unwrap(),
        &[Value::String("task".into())]
    );
    assert_eq!(
        day::project_day(
            &[Source::new(&created.filename, &created.document)],
            date("2026-11-24")
        )
        .wrapped
        .len(),
        1
    );
}

#[test]
fn creation_as_float_keeps_both_entered_dates() {
    let draft = TaskDraft {
        floating: true,
        scheduled: Some(date("2026-11-24")),
        due: Some(date("2026-11-25")),
        ..Default::default()
    };
    let created = creation::task("Float", &draft, date("2026-11-24"), STAMP).unwrap();
    let snapshot = day::project_day(
        &[Source::new(&created.filename, &created.document)],
        date("2026-11-24"),
    );
    assert_eq!(snapshot.upcoming.len(), 1);
    assert_eq!(
        created.document.value("scheduled"),
        Some(&Value::String("2026-11-24".into()))
    );
    assert_eq!(
        created.document.value("due"),
        Some(&Value::String("2026-11-25".into()))
    );
}

#[test]
fn task_metadata_is_written_without_empty_optional_keys_or_duplicate_role_tags() {
    let draft = TaskDraft {
        scheduled: Some(date("2026-11-24")),
        priority: Priority::High,
        tags: vec!["task".into(), "work".into(), "work".into()],
        contexts: vec!["desk".into()],
        projects: vec!["Core".into()],
        start_time: Some("09:30".into()),
        planned_duration: Some(45),
        ..Default::default()
    };
    let created = creation::task("Work", &draft, date("2026-11-24"), STAMP).unwrap();
    let snapshot = day::project_day(
        &[Source::new(&created.filename, &created.document)],
        date("2026-11-24"),
    );
    assert_eq!(snapshot.now[0].projects, ["Core"]);
    assert_eq!(snapshot.now[0].tags, ["task", "work"]);
    assert_eq!(snapshot.now[0].contexts, ["desk"]);
    assert_eq!(
        created.document.value("startTime").unwrap().as_str(),
        Some("09:30")
    );
    assert_eq!(
        created.document.value("plannedDuration").unwrap().as_i64(),
        Some(45)
    );
    assert_eq!(created.document.value("complete_instances"), None);
    assert_eq!(created.document.value("recurrence"), None);
}

#[test]
fn recurring_creation_chooses_the_first_actual_date_not_just_dtstart() {
    let rule = Rule::parse("DTSTART:20261123;FREQ=WEEKLY;BYDAY=FR").unwrap();
    let created = creation::task(
        "Friday",
        &TaskDraft {
            recurrence: Some(rule),
            ..Default::default()
        },
        date("2026-11-24"),
        STAMP,
    )
    .unwrap();
    assert_eq!(
        created.document.value("scheduled").unwrap().as_str(),
        Some("2026-11-27")
    );
    assert_eq!(created.document.value("active_instances"), None);
    let now = creation::task(
        "Friday",
        &TaskDraft {
            recurrence: Some(Rule::parse("DTSTART:20261123;FREQ=WEEKLY;BYDAY=FR").unwrap()),
            ..Default::default()
        },
        date("2026-11-27"),
        STAMP,
    )
    .unwrap();
    assert_eq!(
        now.document
            .value("active_instances")
            .unwrap()
            .as_vec()
            .unwrap(),
        &[Value::String("2026-11-27".into())]
    );
}

#[test]
fn next_occurrence_search_handles_long_intervals_and_impossible_or_expired_rules() {
    let rule = Rule::parse("DTSTART:20200101;FREQ=YEARLY;INTERVAL=10").unwrap();
    assert_eq!(
        rule.next_on_or_after(date("2026-11-24")),
        Some(date("2030-01-01"))
    );
    let created = creation::task(
        "Decade",
        &TaskDraft {
            recurrence: Some(rule),
            ..Default::default()
        },
        date("2026-11-24"),
        STAMP,
    )
    .unwrap();
    assert_eq!(
        created.document.value("scheduled").unwrap().as_str(),
        Some("2030-01-01")
    );
    assert_eq!(
        Rule::parse("DTSTART:20260201;FREQ=MONTHLY;INTERVAL=12;BYMONTHDAY=31")
            .unwrap()
            .next_on_or_after(date("2026-11-24")),
        None
    );
    assert_eq!(
        Rule::parse("DTSTART:20200101;FREQ=DAILY;UNTIL=20200102")
            .unwrap()
            .next_on_or_after(date("2026-11-24")),
        None
    );
    assert_eq!(
        Rule::parse("DTSTART:20261123;FREQ=DAILY;INTERVAL=4294967295")
            .unwrap()
            .next_on_or_after(date("2026-11-24")),
        None
    );
}

#[test]
fn next_period_search_matches_existing_occurrence_windows_for_each_frequency() {
    for raw in [
        "DTSTART:20260307;FREQ=DAILY;INTERVAL=2",
        "DTSTART:20261118;FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE",
        "DTSTART:20260131;FREQ=MONTHLY",
        "DTSTART:20260101;FREQ=MONTHLY;BYDAY=-1FR",
        "DTSTART:20240229;FREQ=YEARLY",
    ] {
        let rule = Rule::parse(raw).unwrap();
        for from in ["2026-01-01", "2026-03-08", "2026-11-24"] {
            let expected = rule
                .occurrences(date(from), date("2030-12-31"))
                .unwrap()
                .first()
                .copied();
            assert_eq!(
                rule.next_on_or_after(date(from)),
                expected,
                "{raw} from {from}"
            );
        }
    }
}

#[test]
fn habit_creation_uses_a_daily_rule_and_separate_weekly_target() {
    let draft = HabitDraft {
        kind: HabitKind::Target { goal: 2.5 },
        starts_on: date("2026-11-24"),
        unit: Some(" listings ".into()),
        target_days_per_week: Some(3),
        body: "Notes\n".into(),
    };
    let created = creation::habit("Job listings", &draft, date("2026-11-24"), STAMP).unwrap();
    let habit = day::read_habit(&created.document).unwrap();
    assert_eq!(habit.kind, draft.kind);
    assert_eq!(habit.target_days_per_week, Some(3));
    assert_eq!(
        created.document.value("recurrence").unwrap().as_str(),
        Some("DTSTART:20261124;FREQ=DAILY")
    );
    assert_eq!(
        created.document.value("habit_unit").unwrap().as_str(),
        Some("listings")
    );
    assert_eq!(created.document.body(), draft.body);
    assert_eq!(created.document.value("habit_entries"), None);
    let check = creation::habit(
        "Check",
        &HabitDraft {
            kind: HabitKind::Check,
            target_days_per_week: Some(7),
            ..draft
        },
        date("2026-11-24"),
        STAMP,
    )
    .unwrap();
    assert_eq!(check.document.value("habit_goal"), None);
    assert_eq!(check.document.value("habit_unit"), None);
    assert_eq!(check.document.value("habit_target_days"), None);
}

#[test]
fn metadata_clears_are_explicit_and_never_strip_task_or_habit_role_tags() {
    let original = source();
    let changed = prepare(
        &original,
        &Command::Edit(TaskEdit {
            scheduled: Change::Clear,
            due: Change::Clear,
            tags: Change::Clear,
            contexts: Change::Clear,
            projects: Change::Clear,
            body: Some(" new body \n\n".into()),
            ..Default::default()
        }),
        STAMP,
    )
    .unwrap();
    assert_eq!(changed.document.value("scheduled"), None);
    assert_eq!(changed.document.value("due"), None);
    assert_eq!(
        changed.document.value("tags").unwrap().as_vec().unwrap(),
        &[Value::String("task".into())]
    );
    assert_eq!(
        changed.document.value("extension"),
        original.value("extension")
    );
    assert_eq!(
        changed.document.value("complete_instances"),
        original.value("complete_instances")
    );
    assert_eq!(changed.document.body(), " new body \n\n");
    assert_eq!(
        changed.undo.unwrap().apply(&changed.document).unwrap(),
        original
    );
}

#[test]
fn unchanged_metadata_and_body_do_not_touch_timestamps_or_create_undo() {
    let original = source();
    let changed = prepare(
        &original,
        &Command::Edit(TaskEdit {
            body: Some(original.body().into()),
            ..Default::default()
        }),
        STAMP,
    )
    .unwrap();
    assert_eq!(changed.document, original);
    assert!(changed.undo.is_none());
}

#[test]
fn habit_settings_change_configuration_but_preserve_recorded_history() {
    let original = Document::parse("---\ntags: [habit, health]\nhabit_type: target\nhabit_goal: 5\nhabit_unit: cups\nhabit_entries: {2026-11-23: 3}\ncomplete_instances: [2026-11-22]\nrecurrence: DTSTART:20261101;FREQ=DAILY\n---\nbody\n").unwrap();
    let changed = prepare(
        &original,
        &Command::EditHabit {
            kind: HabitKind::Limit { goal: 4.5 },
            unit: None,
            target_days_per_week: Some(7),
        },
        STAMP,
    )
    .unwrap();
    assert_eq!(
        day::read_habit(&changed.document).unwrap().kind,
        HabitKind::Limit { goal: 4.5 }
    );
    for key in ["tags", "habit_entries", "complete_instances", "recurrence"] {
        assert_eq!(changed.document.value(key), original.value(key));
    }
    assert_eq!(changed.document.value("habit_unit"), None);
    assert_eq!(changed.document.value("habit_target_days"), None);
    assert_eq!(
        changed.undo.unwrap().apply(&changed.document).unwrap(),
        original
    );
}

#[test]
fn recurrence_edits_prune_only_active_dates_and_stopping_keeps_history() {
    let original = Document::parse("---\ntags: [task]\nrecurrence: DTSTART:20261101;FREQ=DAILY\nactive_instances: [2026-11-23, 2026-11-24]\ncomplete_instances: [2026-11-16]\nskipped_instances: [2026-11-17]\n---\nbody\n").unwrap();
    let rule = Rule::parse("DTSTART:20261123;FREQ=WEEKLY;BYDAY=MO").unwrap();
    let changed = prepare(
        &original,
        &Command::SetRecurrence {
            rule: Some(rule),
            day: date("2026-11-24"),
        },
        STAMP,
    )
    .unwrap();
    assert_eq!(
        changed
            .document
            .value("active_instances")
            .unwrap()
            .as_vec()
            .unwrap(),
        &[Value::String("2026-11-23".into())]
    );
    let stopped = prepare(
        &changed.document,
        &Command::SetRecurrence {
            rule: None,
            day: date("2026-11-24"),
        },
        STAMP,
    )
    .unwrap();
    for key in ["recurrence", "recurrence_anchor", "active_instances"] {
        assert_eq!(stopped.document.value(key), None);
    }
    for key in ["complete_instances", "skipped_instances", "tags"] {
        assert_eq!(stopped.document.value(key), original.value(key));
    }
    assert_eq!(stopped.document.body(), original.body());
}

#[test]
fn invalid_edits_and_creation_fail_without_partial_output() {
    let original = source();
    for clock in ["24:00", "12:60", "9:30", "🦀:", "é:aa"] {
        assert_eq!(
            prepare(
                &original,
                &Command::Edit(TaskEdit {
                    start_time: Change::Set(clock.into()),
                    ..Default::default()
                }),
                STAMP
            ),
            Err(CommandError::InvalidField("startTime"))
        );
    }
    assert_eq!(
        prepare(
            &original,
            &Command::Edit(TaskEdit {
                planned_duration: Change::Set(0),
                ..Default::default()
            }),
            STAMP
        ),
        Err(CommandError::InvalidField("plannedDuration"))
    );
    assert!(
        creation::task(
            "Task",
            &TaskDraft::default(),
            date("2026-11-24"),
            "not a timestamp"
        )
        .is_err()
    );
    for goal in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(
            creation::habit(
                "Bad",
                &HabitDraft {
                    kind: HabitKind::Target { goal },
                    starts_on: date("2026-11-24"),
                    unit: None,
                    target_days_per_week: None,
                    body: String::new()
                },
                date("2026-11-24"),
                STAMP
            )
            .is_err()
        );
    }
    assert_eq!(original, source());
}

#[test]
fn filename_sanitation_keeps_real_numbers_and_handles_unicode_boundaries() {
    assert_eq!(
        creation::task_filename("  Read\t12  chapters.MD "),
        "Read 12 chapters.md"
    );
    assert_eq!(creation::task_filename("<>:\"/\\|?*"), "Untitled.md");
    assert_eq!(creation::task_filename("🐘"), "🐘.md");
    assert_eq!(creation::task_filename("é"), "é.md");
    let long = creation::task_filename(&"🐘".repeat(200));
    assert!(long.len() <= 243);
    assert!(long.strip_suffix(".md").unwrap().encode_utf16().count() <= 200);
    let taken = BTreeSet::from([
        "Read 12 chapters.md".into(),
        "Read 12 chapters (1).md".into(),
    ]);
    assert_eq!(
        creation::unique_filename("Read 12 chapters", &taken).unwrap(),
        "Read 12 chapters (2).md"
    );
}
