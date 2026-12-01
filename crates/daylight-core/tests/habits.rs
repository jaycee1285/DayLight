use daylight_core::habits::*;

fn day(value: &str) -> chrono::NaiveDate {
    parse_day(value).unwrap()
}

fn range(start: &str, end: &str) -> DateRange {
    DateRange::new(day(start), day(end)).unwrap()
}

fn habit(kind: HabitKind) -> Habit {
    Habit {
        kind,
        recurring: true,
        starts_on: Some(day("2026-11-01")),
        target_days_per_week: None,
        complete_instances: Default::default(),
        habit_entries: Default::default(),
    }
}

#[test]
fn absent_limit_entry_is_not_a_recorded_zero() {
    let mut h = habit(HabitKind::Limit { goal: 5.0 });
    let selected = day("2026-11-23");
    let period = range("2026-11-23", "2026-11-23");
    h.complete_instances.insert(selected); // stale compatibility ledger
    let absent = h.project(selected, period).unwrap();
    assert!(!absent.completed);
    assert_eq!(absent.value, None);
    assert_eq!(absent.stats.rate, 0.0);
    h.habit_entries.insert(selected, 0.0);
    let zero = h.project(selected, period).unwrap();
    assert!(zero.completed);
    assert_eq!(zero.value, Some(0.0));
    assert_eq!(zero.stats.rate, 1.0);
}

#[test]
fn numeric_entries_override_both_directions_of_ledger_drift() {
    let mut h = habit(HabitKind::Target { goal: 2.5 });
    let selected = day("2026-11-23");
    let period = range("2026-11-23", "2026-11-23");
    h.habit_entries.insert(selected, 2.5);
    assert!(h.project(selected, period).unwrap().completed);
    h.complete_instances.insert(selected);
    h.habit_entries.insert(selected, 2.0);
    assert!(!h.project(selected, period).unwrap().completed);
    h.habit_entries.remove(&selected);
    assert!(!h.project(selected, period).unwrap().completed);
}

#[test]
fn limit_includes_its_goal_and_fails_above_it() {
    let mut h = habit(HabitKind::Limit { goal: 5.0 });
    let selected = day("2026-11-23");
    let period = range("2026-11-23", "2026-11-23");
    h.habit_entries.insert(selected, 5.0);
    assert!(h.project(selected, period).unwrap().completed);
    h.habit_entries.insert(selected, 5.5);
    assert!(!h.project(selected, period).unwrap().completed);
}

#[test]
fn check_uses_the_completion_ledger() {
    let mut h = habit(HabitKind::Check);
    let selected = day("2026-11-23");
    let period = range("2026-11-23", "2026-11-23");
    h.habit_entries.insert(selected, 100.0);
    assert!(!h.project(selected, period).unwrap().completed);
    h.complete_instances.insert(selected);
    assert!(h.project(selected, period).unwrap().completed);
}

#[test]
fn backfill_selection_does_not_replace_statistics_end_date() {
    let mut h = habit(HabitKind::Target { goal: 2.0 });
    h.habit_entries.insert(day("2026-11-22"), 2.0);
    let before = h.clone();
    let period = range("2026-11-22", "2026-11-23");
    let yesterday = h.project(day("2026-11-22"), period).unwrap();
    let today = h.project(day("2026-11-23"), period).unwrap();
    assert!(yesterday.completed);
    assert!(!today.completed);
    assert_eq!(yesterday.stats, today.stats);
    assert_eq!(yesterday.stats.eligible_days, 2);
    assert_eq!(yesterday.stats.rate, 0.5);
    assert_eq!(h, before); // querying never changes persisted conditions
}

#[test]
fn dtstart_clips_the_inclusive_denominator() {
    let mut h = habit(HabitKind::Check);
    h.starts_on = Some(day("2026-11-22"));
    h.complete_instances = [day("2026-11-21"), day("2026-11-22")].into();
    let stats = h
        .project(day("2026-11-23"), range("2026-11-01", "2026-11-23"))
        .unwrap()
        .stats;
    assert_eq!(stats.eligible_days, 2);
    assert_eq!(stats.completed_days, 1);
    assert_eq!(stats.rate, 0.5);
}

#[test]
fn weekly_target_scales_expected_calendar_days_and_caps_success() {
    let mut h = habit(HabitKind::Check);
    h.target_days_per_week = Some(3);
    h.complete_instances = [day("2026-11-16"), day("2026-11-17")].into();
    let period = range("2026-11-16", "2026-11-22");
    let stats = h.project(day("2026-11-22"), period).unwrap().stats;
    assert_eq!(stats.eligible_days, 7);
    assert_eq!(stats.expected_days, 3.0);
    assert!((stats.rate - 2.0 / 3.0).abs() < 1e-12);
    h.complete_instances
        .extend([day("2026-11-18"), day("2026-11-19")]);
    assert_eq!(
        h.project(day("2026-11-22"), period).unwrap().stats.rate,
        1.0
    );
    // Partial weeks retain the current expected-days formula.
    assert_eq!(
        h.project(day("2026-11-16"), range("2026-11-16", "2026-11-16"))
            .unwrap()
            .stats
            .rate,
        1.0
    );
}

#[test]
fn non_recurring_or_not_started_habits_have_zero_stats() {
    let mut h = habit(HabitKind::Check);
    h.complete_instances.insert(day("2026-11-23"));
    h.recurring = false;
    let p = h
        .project(day("2026-11-23"), range("2026-11-23", "2026-11-23"))
        .unwrap();
    assert!(p.completed);
    assert_eq!(p.stats.eligible_days, 0);
    assert_eq!(p.stats.rate, 0.0);
    h.recurring = true;
    h.starts_on = Some(day("2026-12-01"));
    assert_eq!(
        h.project(day("2026-11-23"), range("2026-11-01", "2026-11-23"))
            .unwrap()
            .stats
            .rate,
        0.0
    );
}

#[test]
fn missing_dtstart_falls_back_to_the_requested_range() {
    let mut h = habit(HabitKind::Check);
    h.starts_on = None;
    h.complete_instances.insert(day("2026-11-23"));
    let stats = h
        .project(day("2026-11-23"), range("2026-11-22", "2026-11-23"))
        .unwrap()
        .stats;
    assert_eq!(stats.eligible_days, 2);
    assert_eq!(stats.rate, 0.5);
}

#[test]
fn ranges_use_sunday_month_start_and_earliest_recurring_dtstart() {
    let today = day("2026-11-23");
    assert_eq!(
        range_for(RangePreset::Week, today, &[]).unwrap(),
        range("2026-11-22", "2026-11-23")
    );
    assert_eq!(
        range_for(RangePreset::Week, day("2026-11-22"), &[]).unwrap(),
        range("2026-11-22", "2026-11-22")
    );
    assert_eq!(
        range_for(RangePreset::Month, today, &[]).unwrap(),
        range("2026-11-01", "2026-11-23")
    );
    let mut early = habit(HabitKind::Check);
    early.starts_on = Some(day("2025-12-31"));
    let mut older_plain = early.clone();
    older_plain.recurring = false;
    older_plain.starts_on = Some(day("2020-01-01"));
    assert_eq!(
        range_for(RangePreset::AllTime, today, &[older_plain, early]).unwrap(),
        range("2025-12-31", "2026-11-23")
    );
    assert_eq!(
        range_for(RangePreset::AllTime, today, &[]).unwrap(),
        range("2026-11-23", "2026-11-23")
    );
    let mut future = habit(HabitKind::Check);
    future.starts_on = Some(day("2027-01-01"));
    assert_eq!(
        range_for(RangePreset::AllTime, today, &[future])
            .unwrap()
            .start(),
        today
    );
}

#[test]
fn calendar_counting_crosses_leap_day_dst_and_year_boundaries() {
    let mut h = habit(HabitKind::Check);
    h.starts_on = None;
    for (start, end, expected) in [
        ("2024-02-28", "2024-03-01", 3),
        ("2026-03-07", "2026-03-09", 3),
        ("2026-10-31", "2026-11-02", 3),
        ("2026-12-31", "2027-01-01", 2),
    ] {
        assert_eq!(
            h.project(day(end), range(start, end))
                .unwrap()
                .stats
                .eligible_days,
            expected
        );
    }
}

#[test]
fn overall_completion_is_an_unweighted_mean_of_habit_rates() {
    let mut complete = habit(HabitKind::Check);
    complete.complete_instances.insert(day("2026-11-23"));
    let incomplete = habit(HabitKind::Target { goal: 2.0 });
    let period = range("2026-11-23", "2026-11-23");
    let projections = [
        complete.project(day("2026-11-23"), period).unwrap(),
        incomplete.project(day("2026-11-23"), period).unwrap(),
    ];
    assert_eq!(overall_rate(&projections), 0.5);
    assert_eq!(overall_rate(&[]), 0.0);
}

#[test]
fn semantic_thresholds_match_the_existing_statistics_display() {
    for (rate, band) in [
        (0.0, CompletionBand::Error),
        (0.699, CompletionBand::Error),
        (0.70, CompletionBand::Warning),
        (0.849, CompletionBand::Warning),
        (0.85, CompletionBand::Success),
        (1.0, CompletionBand::Success),
    ] {
        assert_eq!(CompletionBand::from_rate(rate), band);
    }
}

#[test]
fn malformed_calendar_keys_and_reversed_ranges_are_rejected() {
    for invalid in [
        "2026-02-29",
        "2026-11-31",
        "2026-1-01",
        "2026-11-23T00:00:00Z",
        "yesterday",
        " 2026-11-23",
        "+10000-01-01",
    ] {
        assert!(parse_day(invalid).is_err(), "accepted {invalid}");
    }
    assert_eq!(
        DateRange::new(day("2026-11-24"), day("2026-11-23")),
        Err(HabitError::ReversedRange)
    );
}

#[test]
fn invalid_numeric_configuration_returns_errors_instead_of_nan_statistics() {
    let selected = day("2026-11-23");
    let period = range("2026-11-23", "2026-11-23");
    for goal in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(
            habit(HabitKind::Target { goal }).project(selected, period),
            Err(HabitError::InvalidGoal)
        );
    }
    for target in [0, 8] {
        let mut h = habit(HabitKind::Check);
        h.target_days_per_week = Some(target);
        assert_eq!(
            h.project(selected, period),
            Err(HabitError::InvalidWeeklyTarget)
        );
    }
    let mut h = habit(HabitKind::Limit { goal: 5.0 });
    h.habit_entries.insert(selected, f64::NAN);
    assert_eq!(
        h.project(selected, period),
        Err(HabitError::NonFiniteEntry(selected))
    );
}
