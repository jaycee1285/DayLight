use daylight_core::commands::{Command, CommandError, prepare};
use daylight_core::day::{self, Source};
use daylight_core::document::{Document, Value};
use daylight_core::habits::parse_day;

const STAMP: &str = "2026-11-23T15:00:00-05:00";
fn date(text: &str) -> chrono::NaiveDate {
    parse_day(text).unwrap()
}
fn doc(yaml: &str) -> Document {
    Document::parse(format!("---\n{yaml}\n---\nbody\n")).unwrap()
}
fn query(document: &Document, day: &str) -> day::DaySnapshot {
    day::project_day(&[Source::new("Task.md", document)], date(day))
}

#[test]
fn daily_move_log_finish_and_two_undos_share_the_same_occurrence_identity() {
    let original = doc(
        "tags: [task]\nrecurrence: DTSTART:20261122;FREQ=DAILY\nactive_instances: [2026-11-22, 2026-11-23]\nextension: {retain: yes}",
    );
    let moved = prepare(
        &original,
        &Command::Move {
            instance_date: Some(date("2026-11-22")),
            target: date("2026-11-23"),
        },
        STAMP,
    )
    .unwrap();
    let snapshot = query(&moved.document, "2026-11-23");
    assert_eq!(snapshot.rows().count(), 1);
    let row = &snapshot.now[0];
    assert_eq!(row.id.instance_date, Some(date("2026-11-22")));
    assert_eq!(row.completion_date, date("2026-11-22"));
    let finished = prepare(
        &moved.document,
        &Command::LogAndFinish {
            log_date: date("2026-11-23"),
            completion_date: row.completion_date,
            minutes: 40,
            note: None,
        },
        STAMP,
    )
    .unwrap();
    let done = query(&finished.document, "2026-11-23");
    assert_eq!(done.rows().count(), 1);
    assert_eq!(done.wrapped[0].id, row.id);
    assert_eq!(done.total_minutes, 40);
    assert_eq!(
        finished.document.value("recurrence"),
        original.value("recurrence")
    );
    assert_eq!(
        finished.document.value("extension"),
        original.value("extension")
    );
    let reopened = finished.undo.unwrap().apply(&finished.document).unwrap();
    assert_eq!(reopened, moved.document);
    assert_eq!(moved.undo.unwrap().apply(&reopened).unwrap(), original);
}

#[test]
fn moving_a_finished_occurrence_reopens_only_that_occurrence() {
    let original = doc(
        "tags: [task]\nrecurrence: DTSTART:20261101;FREQ=DAILY\ncomplete_instances: [2026-11-01, 2026-11-22]\nskipped_instances: [2026-11-02]",
    );
    let moved = prepare(
        &original,
        &Command::Move {
            instance_date: Some(date("2026-11-22")),
            target: date("2026-11-23"),
        },
        STAMP,
    )
    .unwrap();
    assert_eq!(
        moved
            .document
            .value("complete_instances")
            .unwrap()
            .as_vec()
            .unwrap(),
        &[Value::String("2026-11-01".into())]
    );
    assert_eq!(
        moved.document.value("skipped_instances"),
        original.value("skipped_instances")
    );
    let snapshot = query(&moved.document, "2026-11-23");
    assert_eq!(snapshot.now.len(), 1);
    assert_eq!(snapshot.now[0].id.instance_date, Some(date("2026-11-22")));
    assert_eq!(
        moved.undo.unwrap().apply(&moved.document).unwrap(),
        original
    );
}

#[test]
fn moving_a_finished_oneoff_keeps_all_prior_completion_history() {
    let original =
        doc("tags: [task]\nstatus: done\ncomplete_instances: [2026-11-01, 2026-11-22, 2026-11-23]");
    let moved = prepare(
        &original,
        &Command::Move {
            instance_date: None,
            target: date("2026-11-23"),
        },
        STAMP,
    )
    .unwrap();
    assert_eq!(
        moved.document.value("complete_instances"),
        original.value("complete_instances")
    );
    assert_eq!(
        moved.document.value("status"),
        Some(&Value::String("open".into()))
    );
    assert_eq!(query(&moved.document, "2026-11-23").now.len(), 1);
    assert_eq!(
        moved.undo.unwrap().apply(&moved.document).unwrap(),
        original
    );
}

#[test]
fn assigning_a_floating_task_a_day_explicitly_reopens_it_without_erasing_due() {
    let original = doc(
        "tags: [task]\nstatus: float\nscheduled: 2026-12-01\ndue: 2026-12-03\ncomplete_instances: [2026-11-01]",
    );
    let moved = prepare(
        &original,
        &Command::Move {
            instance_date: None,
            target: date("2026-11-23"),
        },
        STAMP,
    )
    .unwrap();
    assert_eq!(query(&moved.document, "2026-11-23").now.len(), 1);
    assert_eq!(moved.document.value("due"), original.value("due"));
    assert_eq!(
        moved.document.value("complete_instances"),
        original.value("complete_instances")
    );
    assert_eq!(
        moved.undo.unwrap().apply(&moved.document).unwrap(),
        original
    );
}

#[test]
fn restore_removes_only_the_selected_override_and_keeps_the_rule_and_history() {
    let original = doc(
        "tags: [task]\nrecurrence: DTSTART:20261120;FREQ=DAILY\nactive_instances: [2026-11-20, 2026-11-22]\nrescheduled_instances: {2026-11-20: 2026-11-21, 2026-11-22: 2026-11-23}\ncomplete_instances: [2026-11-01]",
    );
    let restored = prepare(
        &original,
        &Command::RestoreInstance {
            instance_date: date("2026-11-22"),
        },
        STAMP,
    )
    .unwrap();
    let overrides = restored
        .document
        .value("rescheduled_instances")
        .unwrap()
        .as_hash()
        .unwrap();
    assert_eq!(overrides.len(), 1);
    assert!(overrides.contains_key(&Value::String("2026-11-20".into())));
    assert_eq!(
        restored.document.value("recurrence"),
        original.value("recurrence")
    );
    assert_eq!(
        restored.document.value("active_instances"),
        original.value("active_instances")
    );
    assert_eq!(
        restored.document.value("complete_instances"),
        original.value("complete_instances")
    );
    assert!(
        query(&restored.document, "2026-11-22")
            .now
            .iter()
            .any(|row| row.id.instance_date == Some(date("2026-11-22")))
    );
}

#[test]
fn restoring_the_last_override_drops_its_key_and_repeated_restore_is_a_noop() {
    let original = doc(
        "tags: [task]\nrecurrence: DTSTART:20261122;FREQ=DAILY\nactive_instances: [2026-11-22]\nrescheduled_instances: {2026-11-22: 2026-11-23}",
    );
    let command = Command::RestoreInstance {
        instance_date: date("2026-11-22"),
    };
    let first = prepare(&original, &command, STAMP).unwrap();
    assert_eq!(first.document.value("rescheduled_instances"), None);
    let second = prepare(&first.document, &command, "2026-11-23T16:00:00-05:00").unwrap();
    assert_eq!(first.document, second.document);
    assert!(second.undo.is_none());
}

#[test]
fn backdated_time_and_oneoff_completion_use_independent_calendar_dates() {
    let original = doc("tags: [task]\nscheduled: 2026-11-23");
    let row = query(&original, "2026-11-23").now.remove(0);
    let finished = prepare(
        &original,
        &Command::LogAndFinish {
            log_date: date("2026-11-22"),
            completion_date: row.completion_date,
            minutes: 30,
            note: Some("last night".into()),
        },
        STAMP,
    )
    .unwrap();
    assert_eq!(
        finished
            .document
            .value("complete_instances")
            .unwrap()
            .as_vec()
            .unwrap(),
        &[Value::String("2026-11-23".into())]
    );
    assert_eq!(query(&finished.document, "2026-11-22").total_minutes, 30);
    assert_eq!(query(&finished.document, "2026-11-23").total_minutes, 0);
    assert_eq!(query(&finished.document, "2026-11-23").wrapped.len(), 1);
    assert_eq!(
        finished.undo.unwrap().apply(&finished.document).unwrap(),
        original
    );
}

#[test]
fn bad_log_and_finish_cannot_return_a_partial_completion_or_log() {
    let original = doc("tags: [task]\nscheduled: 2026-11-23");
    assert_eq!(
        prepare(
            &original,
            &Command::LogAndFinish {
                log_date: date("2026-11-22"),
                completion_date: date("2026-11-23"),
                minutes: 0,
                note: None
            },
            STAMP
        ),
        Err(CommandError::InvalidMinutes)
    );
    let numeric = doc("tags: [habit]\nhabit_type: target\nhabit_goal: 5");
    assert_eq!(
        prepare(
            &numeric,
            &Command::LogAndFinish {
                log_date: date("2026-11-22"),
                completion_date: date("2026-11-23"),
                minutes: 10,
                note: None
            },
            STAMP
        ),
        Err(CommandError::NumericHabitRequiresValue)
    );
    assert_eq!(original.value("timeEntries"), None);
    assert_eq!(numeric.value("timeEntries"), None);
}

#[test]
fn series_level_move_changes_the_gate_without_changing_occurrence_ledgers() {
    let original = doc(
        "tags: [task]\nrecurrence: DTSTART:20261120;FREQ=DAILY\nactive_instances: [2026-11-20, 2026-11-22]\ncomplete_instances: [2026-11-21]",
    );
    let moved = prepare(
        &original,
        &Command::Move {
            instance_date: None,
            target: date("2026-12-01"),
        },
        STAMP,
    )
    .unwrap();
    let snapshot = query(&moved.document, "2026-11-23");
    assert_eq!(snapshot.upcoming.len(), 1);
    assert!(snapshot.past.is_empty());
    assert_eq!(
        moved.document.value("active_instances"),
        original.value("active_instances")
    );
    assert_eq!(
        moved.document.value("complete_instances"),
        original.value("complete_instances")
    );
    assert_eq!(
        moved.document.value("recurrence"),
        original.value("recurrence")
    );
}

#[test]
fn materialization_is_explicit_requested_day_only_and_idempotent() {
    let original = doc(
        "tags: [task]\nrecurrence: DTSTART:20200101;FREQ=DAILY\nactive_instances: [2020-01-01]\ncomplete_instances: [2020-01-02]",
    );
    let _ = query(&original, "2026-11-23");
    assert_eq!(
        original
            .value("active_instances")
            .unwrap()
            .as_vec()
            .unwrap()
            .len(),
        1
    );
    let command = Command::MaterializeDay {
        day: date("2026-11-23"),
    };
    let prepared = prepare(&original, &command, STAMP).unwrap();
    assert_eq!(
        prepared
            .document
            .value("active_instances")
            .unwrap()
            .as_vec()
            .unwrap(),
        &[
            Value::String("2020-01-01".into()),
            Value::String("2026-11-23".into())
        ]
    );
    assert_eq!(
        prepared.document.value("complete_instances"),
        original.value("complete_instances")
    );
    let again = prepare(&prepared.document, &command, "2026-11-23T16:00:00-05:00").unwrap();
    assert_eq!(again.document, prepared.document);
    assert!(again.undo.is_none());
    assert!(
        query(&prepared.document, "2026-11-24")
            .past
            .iter()
            .any(|row| row.id.instance_date == Some(date("2026-11-23")))
    );
}

#[test]
fn materialization_does_not_resurrect_completed_skipped_or_moved_onto_dates() {
    for extra in [
        "complete_instances: [2026-11-23]",
        "skipped_instances: [2026-11-23]",
        "rescheduled_instances: {2026-11-22: 2026-11-23}",
        "status: float",
        "status: done",
    ] {
        let original = doc(&format!(
            "tags: [task]\nrecurrence: DTSTART:20261120;FREQ=DAILY\n{extra}"
        ));
        let prepared = prepare(
            &original,
            &Command::MaterializeDay {
                day: date("2026-11-23"),
            },
            STAMP,
        )
        .unwrap();
        assert_eq!(prepared.document, original);
        assert!(prepared.undo.is_none());
    }
}

#[test]
fn instance_only_commands_refuse_plain_tasks_and_malformed_series() {
    let original = doc("tags: [task]");
    assert_eq!(
        prepare(
            &original,
            &Command::Move {
                instance_date: Some(date("2026-11-22")),
                target: date("2026-11-23")
            },
            STAMP
        ),
        Err(CommandError::InvalidField("instance_date"))
    );
    assert_eq!(
        prepare(
            &original,
            &Command::RestoreInstance {
                instance_date: date("2026-11-22")
            },
            STAMP
        ),
        Err(CommandError::InvalidField("recurrence"))
    );
    let malformed = doc("tags: [task]\nrecurrence: FREQ=DAILY");
    assert_eq!(
        prepare(
            &malformed,
            &Command::Move {
                instance_date: Some(date("2026-11-22")),
                target: date("2026-11-23")
            },
            STAMP
        ),
        Err(CommandError::InvalidField("recurrence"))
    );
}
