use daylight_core::day::{self, DateGroup, IssueKind, Source};
use daylight_core::document::Document;
use daylight_core::habits::{RangePreset, parse_day};

fn date(text: &str) -> chrono::NaiveDate {
    parse_day(text).unwrap()
}
fn doc(yaml: &str) -> Document {
    Document::parse(format!("---\n{yaml}\n---\nretain body\n")).unwrap()
}

#[test]
fn oneoff_groups_follow_conditions_and_keep_the_quiet_repertoire() {
    let documents = [
        doc("tags: [task]\nscheduled: 2026-11-23"),
        doc("tags: [task]\nscheduled: 2026-11-22"),
        doc("tags: [task]\ndue: 2026-11-24"),
        doc("tags: [task]\ncomplete_instances: [2025-01-01]"),
        doc("tags: [task]\nstatus: done\nscheduled: 2026-11-23"),
        doc("tags: [task]\nstatus: float\nscheduled: 2026-11-22\ndue: 2026-11-23"),
    ];
    let names = [
        "Today.md",
        "Past.md",
        "Future.md",
        "Repertoire.md",
        "Legacy done.md",
        "Float.md",
    ];
    let sources: Vec<_> = documents
        .iter()
        .zip(names)
        .map(|(doc, name)| Source::new(name, doc))
        .collect();
    let before = documents.clone();
    let snapshot = day::project_day(&sources, date("2026-11-23"));
    assert_eq!(snapshot.now.len(), 1);
    assert_eq!(snapshot.past.len(), 1);
    assert_eq!(snapshot.upcoming.len(), 2);
    assert_eq!(snapshot.wrapped.len(), 2);
    assert_eq!(documents, before);
    assert!(snapshot.issues.is_empty());
}

#[test]
fn old_untouched_documents_with_future_dates_are_still_visible() {
    let document = doc("tags: [task]\nscheduled: 2027-01-01\ndateModified: '2020-01-01T00:00:00Z'");
    let snapshot = day::project_day(&[Source::new("Old.md", &document)], date("2026-11-23"));
    assert_eq!(snapshot.upcoming[0].title, "Old");
}

#[test]
fn reusing_a_oneoff_on_a_completed_day_remains_actionable() {
    let document =
        doc("tags: [task]\nscheduled: 2026-11-23\ncomplete_instances: [2026-11-01, 2026-11-23]");
    let snapshot = day::project_day(&[Source::new("Again.md", &document)], date("2026-11-23"));
    assert_eq!(snapshot.now.len(), 1);
    assert!(snapshot.wrapped.is_empty());
}

#[test]
fn fresh_recurring_projection_adds_only_the_selected_day_and_never_writes() {
    let document = doc("tags: [task]\nrecurrence: DTSTART:20200101;FREQ=DAILY");
    let before = document.clone();
    let snapshot = day::project_day(&[Source::new("Daily.md", &document)], date("2026-11-23"));
    assert_eq!(snapshot.now.len(), 1);
    assert_eq!(snapshot.now[0].id.instance_date, Some(date("2026-11-23")));
    assert!(snapshot.past.is_empty());
    assert_eq!(document, before);
    let past = day::project_day(&[Source::new("Daily.md", &document)], date("2025-12-31"));
    assert_eq!(past.now[0].id.instance_date, Some(date("2025-12-31")));
    assert_eq!(document, before);
}

#[test]
fn existing_unresolved_dates_stay_visible_and_resolved_overlap_is_ignored() {
    let document = doc(
        "tags: [task]\nrecurrence: DTSTART:20260101;FREQ=DAILY\nactive_instances: [2026-01-01, 2026-11-21, 2026-11-22]\ncomplete_instances: [2026-11-21]\nskipped_instances: [2026-11-22]",
    );
    let snapshot = day::project_day(&[Source::new("Daily.md", &document)], date("2026-11-23"));
    assert_eq!(snapshot.past.len(), 1);
    assert_eq!(snapshot.past[0].id.instance_date, Some(date("2026-01-01")));
    assert_eq!(snapshot.now.len(), 1);
}

#[test]
fn an_override_target_suppresses_the_selected_days_own_generated_occurrence() {
    let document = doc(
        "tags: [task]\nrecurrence: DTSTART:20261122;FREQ=DAILY\nactive_instances: [2026-11-22]\nrescheduled_instances: {2026-11-22: 2026-11-23}",
    );
    let snapshot = day::project_day(&[Source::new("Moved.md", &document)], date("2026-11-23"));
    assert_eq!(snapshot.now.len(), 1);
    assert_eq!(snapshot.rows().count(), 1);
    assert_eq!(snapshot.now[0].id.instance_date, Some(date("2026-11-22")));
    assert_eq!(snapshot.now[0].effective_date, Some(date("2026-11-23")));
}

#[test]
fn a_rule_date_already_materialized_by_an_older_client_is_also_suppressed() {
    let document = doc(
        "tags: [task]\nrecurrence: DTSTART:20261122;FREQ=DAILY\nactive_instances: [2026-11-22, 2026-11-23]\nrescheduled_instances: {2026-11-22: 2026-11-23}",
    );
    let snapshot = day::project_day(&[Source::new("Moved.md", &document)], date("2026-11-23"));
    assert_eq!(snapshot.rows().count(), 1);
    assert_eq!(snapshot.now[0].id.instance_date, Some(date("2026-11-22")));
    assert!(
        document
            .raw()
            .contains("active_instances: [2026-11-22, 2026-11-23]")
    );
}

#[test]
fn completed_moved_occurrence_keeps_its_identity_in_wrapped() {
    let document = doc(
        "tags: [task]\nrecurrence: DTSTART:20261120;FREQ=WEEKLY;BYDAY=FR\ncomplete_instances: [2026-11-20]\nrescheduled_instances: {2026-11-20: 2026-11-23}",
    );
    let snapshot = day::project_day(&[Source::new("Moved.md", &document)], date("2026-11-23"));
    assert_eq!(snapshot.wrapped.len(), 1);
    assert_eq!(
        snapshot.wrapped[0].id.instance_date,
        Some(date("2026-11-20"))
    );
    assert!(snapshot.wrapped[0].completed_on_day);
}

#[test]
fn floating_and_closed_series_do_not_leak_active_rows_into_now() {
    for (status, expected) in [("float", DateGroup::Upcoming), ("done", DateGroup::Wrapped)] {
        let document = doc(&format!(
            "tags: [task]\nstatus: {status}\nrecurrence: DTSTART:20261122;FREQ=DAILY\nactive_instances: [2026-11-22, 2026-11-23]"
        ));
        let snapshot = day::project_day(&[Source::new("Series.md", &document)], date("2026-11-23"));
        assert_eq!(snapshot.rows().count(), 1);
        assert_eq!(snapshot.rows().next().unwrap().group, expected);
    }
}

#[test]
fn future_series_schedule_hides_nonoverridden_dates_but_keeps_explicit_moves() {
    let document = doc(
        "tags: [task]\nrecurrence: DTSTART:20261120;FREQ=DAILY\nscheduled: 2026-12-01\nactive_instances: [2026-11-20, 2026-11-21]\nrescheduled_instances: {2026-11-21: 2026-11-23}",
    );
    let snapshot = day::project_day(&[Source::new("Series.md", &document)], date("2026-11-23"));
    assert_eq!(snapshot.rows().count(), 1);
    assert_eq!(snapshot.now[0].id.instance_date, Some(date("2026-11-21")));
}

#[test]
fn totals_count_a_document_once_despite_multiple_rows_and_repeated_sessions() {
    let document = doc(
        "tags: [task]\nrecurrence: DTSTART:20261120;FREQ=DAILY\nactive_instances: [2026-11-20, 2026-11-21]\ntimeEntries: [{date: 2026-11-23, minutes: 10}, {date: 2026-11-23, minutes: 15}, {date: 2026-11-22, minutes: 90}]",
    );
    let snapshot = day::project_day(&[Source::new("Many.md", &document)], date("2026-11-23"));
    assert_eq!(snapshot.rows().count(), 3);
    assert_eq!(snapshot.total_minutes, 25);
    assert!(snapshot.rows().all(|row| row.minutes_on_day == 25));
}

#[test]
fn habits_are_not_task_rows_and_generic_notes_do_not_contribute_time() {
    let habit = doc("tags: [habit]\ntimeEntries: [{date: 2026-11-23, minutes: 5}]");
    let note = doc("tags: [note]\ntimeEntries: [{date: 2026-11-23, minutes: 99}]");
    let snapshot = day::project_day(
        &[
            Source::new("Habit.md", &habit),
            Source::new("Note.md", &note),
        ],
        date("2026-11-23"),
    );
    assert_eq!(snapshot.rows().count(), 0);
    assert_eq!(snapshot.total_minutes, 5);
}

#[test]
fn duplicate_inputs_conflict_copies_and_bad_documents_are_reported_without_hiding_good_rows() {
    let good =
        doc("tags: [task]\nscheduled: 2026-11-23\ntimeEntries: [{date: 2026-11-23, minutes: 10}]");
    let bad = doc("tags: [task]\nrecurrence: FREQ=DAILY");
    let snapshot = day::project_day(
        &[
            Source::new("Good.md", &good),
            Source::new("Good.md", &good),
            Source::new("Good.sync-conflict-123.md", &good),
            Source::new("Bad.md", &bad),
        ],
        date("2026-11-23"),
    );
    assert_eq!(snapshot.now.len(), 1);
    assert_eq!(snapshot.total_minutes, 10);
    assert_eq!(snapshot.issues.len(), 3);
    assert!(
        snapshot
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::DuplicateIdentity)
    );
    assert!(
        snapshot
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::ConflictCopy)
    );
    assert!(
        snapshot
            .issues
            .iter()
            .any(|issue| issue.message.contains("DTSTART"))
    );
}

#[test]
fn stable_order_puts_finished_rows_before_the_quiet_wrapped_repertoire() {
    let quiet = doc("tags: [task]");
    let done = doc("tags: [task]\ncomplete_instances: [2026-11-23]");
    let snapshot = day::project_day(
        &[
            Source::new("AAA quiet.md", &quiet),
            Source::new("ZZZ done.md", &done),
        ],
        date("2026-11-23"),
    );
    assert_eq!(snapshot.wrapped[0].title, "ZZZ done");
    let reversed = day::project_day(
        &[
            Source::new("ZZZ done.md", &done),
            Source::new("AAA quiet.md", &quiet),
        ],
        date("2026-11-23"),
    );
    assert_eq!(snapshot, reversed);
}

#[test]
fn urgency_uses_priority_and_effective_overdue_days_with_deterministic_ties() {
    let first = doc("tags: [task]\npriority: high\nscheduled: 2026-11-23");
    let second = doc("tags: [task]\npriority: normal\nscheduled: 2026-11-23");
    let snapshot = day::project_day(
        &[
            Source::new("Z high.md", &first),
            Source::new("B normal.md", &second),
            Source::new("A normal.md", &second),
        ],
        date("2026-11-23"),
    );
    assert_eq!(
        snapshot
            .now
            .iter()
            .map(|row| row.title.as_str())
            .collect::<Vec<_>>(),
        ["Z high", "A normal", "B normal"]
    );
    let recurring = doc(
        "tags: [task]\npriority: high\nrecurrence: DTSTART:20261120;FREQ=DAILY\nactive_instances: [2026-11-20]",
    );
    let snapshot = day::project_day(&[Source::new("Old.md", &recurring)], date("2026-11-23"));
    assert_eq!(snapshot.past[0].urgency, 16);
}

#[test]
fn legacy_todo_is_projected_as_open_without_changing_source() {
    let document = doc("tags: [task]\nstatus: todo\nscheduled: 2026-11-23");
    let snapshot = day::project_day(&[Source::new("Legacy.md", &document)], date("2026-11-23"));
    assert_eq!(snapshot.now.len(), 1);
    assert_eq!(snapshot.issues[0].kind, IssueKind::Warning);
    assert!(document.raw().contains("status: todo"));
}

#[test]
fn skipped_start_day_does_not_return_as_a_manual_schedule_row() {
    let document = doc(
        "tags: [task]\nrecurrence: DTSTART:20261123;FREQ=DAILY\nscheduled: 2026-11-23\nskipped_instances: [2026-11-23]",
    );
    let snapshot = day::project_day(&[Source::new("Skipped.md", &document)], date("2026-11-23"));
    assert!(snapshot.now.is_empty());
}

#[test]
fn habit_documents_feed_the_shared_numeric_truth_and_ranges() {
    let limit = doc(
        "tags: [habit]\nhabit_type: limit\nhabit_goal: 5\nrecurrence: DTSTART:20261122;FREQ=DAILY\nhabit_entries: {2026-11-22: 0}\ncomplete_instances: [2026-11-23]",
    );
    let sources = [Source::new("Limit.md", &limit)];
    let yesterday = day::project_habits(
        &sources,
        date("2026-11-22"),
        date("2026-11-23"),
        RangePreset::Week,
    )
    .unwrap();
    let today = day::project_habits(
        &sources,
        date("2026-11-23"),
        date("2026-11-23"),
        RangePreset::Week,
    )
    .unwrap();
    assert!(yesterday.rows[0].projection.completed);
    assert!(!today.rows[0].projection.completed);
    assert_eq!(yesterday.range, today.range);
    assert_eq!(yesterday.overall_rate, 0.5);
    assert_eq!(today.overall_rate, 0.5);
}

#[test]
fn invalid_habits_are_isolated_from_valid_habits_and_alltime_start() {
    let bad = doc(
        "tags: [habit]\nhabit_type: target\nhabit_goal: -1\nrecurrence: DTSTART:20200101;FREQ=DAILY",
    );
    let good = doc(
        "tags: [habit]\nhabit_type: target\nhabit_goal: 2.5\nrecurrence: DTSTART:20261122;FREQ=DAILY\nhabit_entries: {2026-11-23: 2.5}",
    );
    let snapshot = day::project_habits(
        &[Source::new("Bad.md", &bad), Source::new("Good.md", &good)],
        date("2026-11-23"),
        date("2026-11-23"),
        RangePreset::AllTime,
    )
    .unwrap();
    assert_eq!(snapshot.rows.len(), 1);
    assert_eq!(snapshot.range.start(), date("2026-11-22"));
    assert_eq!(snapshot.issues.len(), 1);
    assert!(snapshot.rows[0].projection.completed);
}

#[test]
fn the_entire_wrapped_repertoire_is_available_without_the_prototype_twelve_row_cap() {
    let document = doc("tags: [task]");
    let names: Vec<_> = (0..27)
        .map(|index| format!("Repertoire {index:02}.md"))
        .collect();
    let sources: Vec<_> = names
        .iter()
        .map(|name| Source::new(name, &document))
        .collect();
    let snapshot = day::project_day(&sources, date("2026-11-23"));
    assert_eq!(snapshot.wrapped.len(), 27);
    assert_eq!(snapshot.wrapped.last().unwrap().title, "Repertoire 26");
}

#[test]
fn legacy_project_is_visible_but_an_explicit_plural_list_takes_precedence() {
    let legacy = doc("tags: [task]\nproject: ' Shared crate '");
    let plural = doc("tags: [task]\nproject: 'Shared crate'\nprojects: []");
    assert_eq!(query_projects(&legacy), ["Shared crate"]);
    assert!(query_projects(&plural).is_empty());
    assert!(legacy.raw().contains("project: ' Shared crate '"));
}

fn query_projects(document: &Document) -> Vec<String> {
    day::project_day(&[Source::new("Task.md", document)], date("2026-11-23"))
        .wrapped
        .remove(0)
        .projects
}

#[test]
fn legacy_subtask_links_resolve_to_provider_identity_without_rewriting_source() {
    let parent = doc("tags: [task]\nscheduled: 2026-11-23");
    let child = doc("tags: [task]\nstatus: float\nparentId: md-0d27e6c5");
    let before = child.raw().to_owned();
    let sources = [
        Source {
            id: "provider-parent",
            filename: "Parent.md",
            document: &parent,
        },
        Source::new("Child.md", &child),
    ];
    let snapshot = day::project_day(&sources, date("2026-11-23"));
    let row = snapshot.rows().find(|row| row.title == "Child").unwrap();
    assert_eq!(row.parent_id.as_deref(), Some("provider-parent"));
    assert_eq!(child.raw(), before);
    assert_eq!(snapshot.rows().count(), 2);
}
