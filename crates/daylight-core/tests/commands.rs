use daylight_core::commands::{Command, CommandError, Reuse, prepare};
use daylight_core::document::{Document, Edit, Value};
use daylight_core::habits::{DateRange, Habit, HabitKind, parse_day};
use std::collections::{BTreeMap, BTreeSet};

const ORIGINAL: &str = include_str!("fixtures/preserved.md");
const STAMP: &str = "2026-11-23T15:00:00-05:00";

#[test]
fn check_habit_can_be_unchecked_without_a_session_token_and_keeps_other_history() {
    let source=Document::parse("---\ntags: [habit]\nhabit_type: check\nrecurrence: DTSTART:20261101;FREQ=DAILY\ncomplete_instances: ['2026-11-20','2026-11-23']\nactive_instances: ['2026-11-22']\nextension: {keep: yes}\n---\nKeep body\n").unwrap();
    let unchecked = prepare(
        &source,
        &Command::SetHabitCheck {
            date: day("2026-11-23"),
            completed: false,
        },
        STAMP,
    )
    .unwrap();
    assert_eq!(
        values(&unchecked.document, "complete_instances"),
        vec![Value::String("2026-11-20".into())]
    );
    assert_eq!(
        values(&unchecked.document, "active_instances"),
        vec![
            Value::String("2026-11-22".into()),
            Value::String("2026-11-23".into())
        ]
    );
    assert_eq!(unchecked.document.body(), source.body());
    assert_eq!(
        unchecked.document.value("extension"),
        source.value("extension")
    );
    assert_eq!(
        unchecked.undo.unwrap().apply(&unchecked.document).unwrap(),
        source
    );
    let checked = prepare(
        &unchecked.document,
        &Command::SetHabitCheck {
            date: day("2026-11-23"),
            completed: true,
        },
        STAMP,
    )
    .unwrap();
    assert_eq!(
        values(&checked.document, "complete_instances"),
        values(&source, "complete_instances")
    );
    assert_eq!(
        values(&checked.document, "active_instances"),
        values(&source, "active_instances")
    );
    assert!(
        prepare(
            &source,
            &Command::ClearHabitValue {
                date: day("2026-11-23")
            },
            STAMP
        )
        .is_err()
    );
    assert!(
        prepare(
            &Document::parse(ORIGINAL).unwrap(),
            &Command::SetHabitCheck {
                date: day("2026-11-23"),
                completed: false
            },
            STAMP
        )
        .is_err()
    );
}

#[test]
fn clearing_numeric_habit_restores_absence_without_touching_compatibility_ledgers() {
    let source=Document::parse("---\ntags: [habit]\nhabit_type: limit\nhabit_goal: 5\nhabit_entries: {'2026-11-22': 4, '2026-11-23': 0}\ncomplete_instances: ['2026-11-23']\nactive_instances: ['2026-11-20']\n---\nKeep body\n").unwrap();
    let cleared = prepare(
        &source,
        &Command::ClearHabitValue {
            date: day("2026-11-23"),
        },
        STAMP,
    )
    .unwrap();
    assert!(
        !cleared
            .document
            .value("habit_entries")
            .unwrap()
            .as_hash()
            .unwrap()
            .contains_key(&Value::String("2026-11-23".into()))
    );
    for key in ["complete_instances", "active_instances"] {
        assert_eq!(cleared.document.value(key), source.value(key));
    }
    assert_eq!(
        cleared.undo.unwrap().apply(&cleared.document).unwrap(),
        source
    );
    let last = prepare(
        &cleared.document,
        &Command::ClearHabitValue {
            date: day("2026-11-22"),
        },
        STAMP,
    )
    .unwrap();
    assert_eq!(last.document.value("habit_entries"), None);
    assert!(
        prepare(
            &source,
            &Command::SetHabitCheck {
                date: day("2026-11-23"),
                completed: false
            },
            STAMP
        )
        .is_err()
    );
}

fn day(text: &str) -> chrono::NaiveDate {
    parse_day(text).unwrap()
}

fn values(document: &Document, key: &str) -> Vec<Value> {
    document
        .value(key)
        .and_then(Value::as_vec)
        .cloned()
        .unwrap_or_default()
}

#[test]
fn oneoff_completion_removes_scheduled_but_preserves_earlier_completions() {
    let original = Document::parse(ORIGINAL).unwrap();
    let prepared = prepare(
        &original,
        &Command::Complete {
            date: day("2026-11-23"),
        },
        STAMP,
    )
    .unwrap();
    assert_eq!(prepared.document.value("scheduled"), None);
    assert_eq!(
        values(&prepared.document, "complete_instances"),
        vec![
            Value::String("2026-11-01".into()),
            Value::String("2026-11-23".into())
        ]
    );
    assert_eq!(prepared.document.value("tags"), original.value("tags"));
    assert_eq!(
        prepared.document.value("extension"),
        original.value("extension")
    );
    assert_eq!(prepared.document.body(), original.body());
    assert_eq!(
        prepared.document.value("dateModified"),
        Some(&Value::String(STAMP.into()))
    );
    assert_eq!(original.raw(), ORIGINAL);
}

#[test]
fn completion_undo_is_an_exact_inverse_including_scheduled_and_source_bytes() {
    let original = Document::parse(ORIGINAL).unwrap();
    let prepared = prepare(
        &original,
        &Command::Complete {
            date: day("2026-11-23"),
        },
        STAMP,
    )
    .unwrap();
    let restored = prepared.undo.unwrap().apply(&prepared.document).unwrap();
    assert_eq!(restored, original);
    assert!(restored.raw().contains("scheduled: '2026-11-23'"));
}

#[test]
fn undo_refuses_to_overwrite_even_an_unrelated_newer_edit() {
    let original = Document::parse(ORIGINAL).unwrap();
    let prepared = prepare(
        &original,
        &Command::Complete {
            date: day("2026-11-23"),
        },
        STAMP,
    )
    .unwrap();
    let newer = prepared
        .document
        .patch(
            &[(
                "extension",
                Edit::Set(Value::String("external update".into())),
            )],
            None,
        )
        .unwrap();
    assert_eq!(
        prepared.undo.unwrap().apply(&newer),
        Err(CommandError::StaleUndo)
    );
    assert_eq!(
        newer.value("extension"),
        Some(&Value::String("external update".into()))
    );
}

#[test]
fn completing_twice_is_a_noop_and_does_not_rewrite_the_timestamp() {
    let original = Document::parse(ORIGINAL).unwrap();
    let command = Command::Complete {
        date: day("2026-11-23"),
    };
    let first = prepare(&original, &command, STAMP).unwrap();
    let second = prepare(&first.document, &command, "2026-11-23T16:00:00-05:00").unwrap();
    assert_eq!(second.document, first.document);
    assert!(second.undo.is_none());
}

#[test]
fn reusing_a_completed_task_retains_history_and_unsupplied_dates() {
    let original = Document::parse(ORIGINAL).unwrap();
    let done = prepare(
        &original,
        &Command::Complete {
            date: day("2026-11-23"),
        },
        STAMP,
    )
    .unwrap();
    let reused = prepare(
        &done.document,
        &Command::Reuse(Reuse {
            scheduled: Some(day("2026-11-24")),
            ..Default::default()
        }),
        STAMP,
    )
    .unwrap();
    assert_eq!(
        reused.document.value("complete_instances"),
        done.document.value("complete_instances")
    );
    assert_eq!(
        reused.document.value("scheduled"),
        Some(&Value::String("2026-11-24".into()))
    );
    assert_eq!(reused.document.value("due"), original.value("due"));
    assert_eq!(
        reused.document.value("extension"),
        original.value("extension")
    );
}

#[test]
fn floating_readd_keeps_entered_dates_and_merges_without_replacing_tags() {
    let original = Document::parse(ORIGINAL).unwrap();
    let reused = prepare(
        &original,
        &Command::Reuse(Reuse {
            floating: true,
            tags: vec!["home".into(), "new".into()],
            projects: vec!["Shared crate".into()],
            ..Default::default()
        }),
        STAMP,
    )
    .unwrap();
    assert_eq!(
        reused.document.value("status"),
        Some(&Value::String("float".into()))
    );
    assert_eq!(
        reused.document.value("scheduled"),
        original.value("scheduled")
    );
    assert_eq!(
        values(&reused.document, "tags"),
        vec![
            Value::String("task".into()),
            Value::String("home".into()),
            Value::String("new".into())
        ]
    );
    assert_eq!(
        reused.document.value("complete_instances"),
        original.value("complete_instances")
    );
}

#[test]
fn recurring_completion_uses_original_date_and_retains_rule_and_override() {
    let original = Document::parse("---\ntags: [task]\nrecurrence: DTSTART:20261122;FREQ=DAILY\nactive_instances: [2026-11-22]\nrescheduled_instances: {2026-11-22: 2026-11-23}\nskipped_instances:\n---\nbody\n").unwrap();
    let completed = prepare(
        &original,
        &Command::Complete {
            date: day("2026-11-22"),
        },
        STAMP,
    )
    .unwrap();
    assert_eq!(completed.document.value("active_instances"), None);
    assert_eq!(
        values(&completed.document, "complete_instances"),
        vec![Value::String("2026-11-22".into())]
    );
    assert_eq!(
        completed.document.value("recurrence"),
        original.value("recurrence")
    );
    assert_eq!(
        completed.document.value("rescheduled_instances"),
        original.value("rescheduled_instances")
    );
    assert_eq!(
        completed.undo.unwrap().apply(&completed.document).unwrap(),
        original
    );
}

#[test]
fn repeated_backdated_sessions_append_and_keep_nested_extensions() {
    let original = Document::parse("---\ntags: [task]\ntimeEntries:\n  - date: 2026-11-22\n    minutes: 5\n    createdAt: '2026-11-23T12:00:00Z'\n    extension: {keep: yes}\n---\nnotes\n").unwrap();
    let log = Command::AppendTime {
        date: day("2026-11-22"),
        minutes: 15,
        note: Some("last night".into()),
    };
    let first = prepare(&original, &log, STAMP).unwrap();
    let second = prepare(&first.document, &log, STAMP).unwrap();
    let entries = values(&second.document, "timeEntries");
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0], values(&original, "timeEntries")[0]);
    assert_eq!(entries[1]["date"].as_str(), Some("2026-11-22"));
    assert_eq!(entries[1]["createdAt"].as_str(), Some(STAMP));
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry["minutes"].as_i64().unwrap())
            .sum::<i64>(),
        35
    );
    assert_eq!(second.document.body(), original.body());
}

#[test]
fn numeric_backfill_updates_entries_without_touching_compatibility_ledgers() {
    let original = Document::parse("---\ntags: [habit]\nhabit_type: limit\nhabit_goal: 5\nhabit_entries: {2026-11-21: 3}\nactive_instances: [2026-11-22]\ncomplete_instances: [2026-11-20]\n---\nnotes\n").unwrap();
    let prepared = prepare(
        &original,
        &Command::SetHabitValue {
            date: day("2026-11-22"),
            value: 0.0,
        },
        STAMP,
    )
    .unwrap();
    let entries = prepared.document.value("habit_entries").unwrap();
    assert_eq!(entries["2026-11-21"].as_i64(), Some(3));
    assert_eq!(entries["2026-11-22"].as_i64(), Some(0));
    assert_eq!(
        prepared.document.value("active_instances"),
        original.value("active_instances")
    );
    assert_eq!(
        prepared.document.value("complete_instances"),
        original.value("complete_instances")
    );
    // The same numeric truth that was prepared for writing produces the daily view.
    let h = Habit {
        kind: HabitKind::Limit { goal: 5.0 },
        recurring: true,
        starts_on: Some(day("2026-11-21")),
        target_days_per_week: None,
        complete_instances: BTreeSet::new(),
        habit_entries: BTreeMap::from([
            (
                day("2026-11-21"),
                entries["2026-11-21"].as_i64().unwrap() as f64,
            ),
            (
                day("2026-11-22"),
                entries["2026-11-22"].as_i64().unwrap() as f64,
            ),
        ]),
    };
    assert!(
        h.project(
            day("2026-11-22"),
            DateRange::new(day("2026-11-21"), day("2026-11-22")).unwrap()
        )
        .unwrap()
        .completed
    );
    assert_eq!(
        prepared.undo.unwrap().apply(&prepared.document).unwrap(),
        original
    );
}

#[test]
fn numeric_habit_value_changes_are_idempotent_and_preserve_decimal_goals() {
    let original =
        Document::parse("---\ntags: [habit]\nhabit_type: target\nhabit_goal: 2.5\n---\n").unwrap();
    let command = Command::SetHabitValue {
        date: day("2026-11-22"),
        value: 2.5,
    };
    let first = prepare(&original, &command, STAMP).unwrap();
    assert_eq!(
        first.document.value("habit_entries").unwrap()["2026-11-22"].as_f64(),
        Some(2.5)
    );
    assert_eq!(
        first.document.value("habit_goal"),
        original.value("habit_goal")
    );
    let second = prepare(&first.document, &command, "2026-11-23T16:00:00-05:00").unwrap();
    assert_eq!(second.document, first.document);
    assert!(second.undo.is_none());
}

#[test]
fn bad_inputs_do_not_return_a_prepared_write() {
    let plain = Document::parse(ORIGINAL).unwrap();
    assert_eq!(
        prepare(
            &plain,
            &Command::Complete {
                date: day("2026-11-23")
            },
            ""
        ),
        Err(CommandError::InvalidTimestamp)
    );
    assert_eq!(
        prepare(
            &plain,
            &Command::AppendTime {
                date: day("2026-11-22"),
                minutes: 0,
                note: None
            },
            STAMP
        ),
        Err(CommandError::InvalidMinutes)
    );
    let numeric = Document::parse("---\nhabit_type: target\nhabit_goal: 2.5\n---\n").unwrap();
    for value in [-1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(
            prepare(
                &numeric,
                &Command::SetHabitValue {
                    date: day("2026-11-22"),
                    value
                },
                STAMP
            ),
            Err(CommandError::InvalidHabitValue)
        );
    }
    assert_eq!(
        prepare(
            &numeric,
            &Command::Complete {
                date: day("2026-11-22")
            },
            STAMP
        ),
        Err(CommandError::NumericHabitRequiresValue)
    );
    assert_eq!(plain.raw(), ORIGINAL);
}

#[test]
fn reuse_does_not_replace_a_recurring_series() {
    let original =
        Document::parse("---\ntags: [task]\nrecurrence: DTSTART:20261122;FREQ=DAILY\n---\n")
            .unwrap();
    assert_eq!(
        prepare(&original, &Command::Reuse(Reuse::default()), STAMP),
        Err(CommandError::RecurringReuse)
    );
}

#[test]
fn empty_lists_are_read_as_empty_but_malformed_lists_are_refused() {
    let original = Document::parse("---\ntags: [task]\ncomplete_instances:\n---\n").unwrap();
    let completed = prepare(
        &original,
        &Command::Complete {
            date: day("2026-11-23"),
        },
        STAMP,
    )
    .unwrap();
    assert_eq!(values(&completed.document, "complete_instances").len(), 1);
    let malformed =
        Document::parse("---\ncomplete_instances: definitely-not-a-list\n---\n").unwrap();
    assert_eq!(
        prepare(
            &malformed,
            &Command::Complete {
                date: day("2026-11-23")
            },
            STAMP
        ),
        Err(CommandError::InvalidField("complete_instances"))
    );
}

#[test]
fn reusing_a_legacy_project_task_merges_the_visible_project_instead_of_hiding_it() {
    let original = Document::parse("---\ntags: [task]\nproject: 'Shared crate'\n---\n").unwrap();
    let prepared = prepare(
        &original,
        &Command::Reuse(Reuse {
            projects: vec!["New work".into()],
            ..Default::default()
        }),
        STAMP,
    )
    .unwrap();
    assert_eq!(
        values(&prepared.document, "projects"),
        [
            Value::String("Shared crate".into()),
            Value::String("New work".into())
        ]
    );
    assert_eq!(
        prepared.document.value("project"),
        original.value("project")
    );
}
