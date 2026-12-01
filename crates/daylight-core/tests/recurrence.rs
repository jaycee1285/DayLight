use daylight_core::habits::parse_day;
use daylight_core::recurrence::Rule;

fn day(text: &str) -> chrono::NaiveDate {
    parse_day(text).unwrap()
}
fn occurrences(raw: &str, from: &str, to: &str) -> Vec<String> {
    Rule::parse(raw)
        .unwrap()
        .occurrences(day(from), day(to))
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[test]
fn daily_intervals_use_calendar_days_across_dst_boundaries() {
    let spring = Rule::parse("DTSTART:20260307;FREQ=DAILY;INTERVAL=2").unwrap();
    assert!(!spring.occurs_on(day("2026-03-08")));
    assert!(spring.occurs_on(day("2026-03-09")));
    let autumn = Rule::parse("DTSTART:20261031;FREQ=DAILY;INTERVAL=2").unwrap();
    assert!(autumn.occurs_on(day("2026-11-02")));
    assert!(!autumn.occurs_on(day("2026-10-30")));
}

#[test]
fn weekly_intervals_keep_the_dtstart_rolling_week_anchor() {
    let rule = Rule::parse("DTSTART:20261118;FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE").unwrap();
    for date in ["2026-11-18", "2026-11-23", "2026-12-02"] {
        assert!(rule.occurs_on(day(date)), "missing {date}");
    }
    for date in ["2026-11-17", "2026-11-19", "2026-11-25", "2026-11-30"] {
        assert!(!rule.occurs_on(day(date)), "extra {date}");
    }
}

#[test]
fn weekly_without_byday_uses_dtstart_weekday() {
    assert_eq!(
        occurrences("DTSTART:20261120;FREQ=WEEKLY", "2026-11-20", "2026-12-04"),
        ["2026-11-20", "2026-11-27", "2026-12-04"]
    );
}

#[test]
fn monthly_missing_days_are_skipped_instead_of_clamped_or_rolled() {
    assert_eq!(
        occurrences(
            "DTSTART:20260131;FREQ=MONTHLY;BYMONTHDAY=31",
            "2026-01-01",
            "2026-03-31"
        ),
        ["2026-01-31", "2026-03-31"]
    );
    assert_eq!(
        occurrences("DTSTART:20260131;FREQ=MONTHLY", "2026-02-01", "2026-03-31"),
        ["2026-03-31"]
    );
    assert_eq!(
        occurrences(
            "DTSTART:20260115;FREQ=MONTHLY;INTERVAL=2;BYMONTHDAY=15",
            "2026-01-01",
            "2026-05-31"
        ),
        ["2026-01-15", "2026-03-15", "2026-05-15"]
    );
}

#[test]
fn monthly_ordinal_and_last_weekday_patterns_match_the_kotlin_dialect() {
    assert_eq!(
        occurrences(
            "DTSTART:20260101;FREQ=MONTHLY;BYDAY=2TU",
            "2026-01-01",
            "2026-03-31"
        ),
        ["2026-01-13", "2026-02-10", "2026-03-10"]
    );
    assert_eq!(
        occurrences(
            "DTSTART:20260101;FREQ=MONTHLY;BYDAY=-1FR",
            "2026-01-01",
            "2026-03-31"
        ),
        ["2026-01-30", "2026-02-27", "2026-03-27"]
    );
}

#[test]
fn yearly_leap_day_only_occurs_in_matching_leap_years() {
    assert_eq!(
        occurrences("DTSTART:20240229;FREQ=YEARLY", "2024-01-01", "2028-12-31"),
        ["2024-02-29", "2028-02-29"]
    );
}

#[test]
fn until_and_window_bounds_are_inclusive_and_expired_rules_are_empty() {
    assert_eq!(
        occurrences(
            "DTSTART:20261120;FREQ=DAILY;UNTIL=20261123",
            "2026-11-22",
            "2026-11-25"
        ),
        ["2026-11-22", "2026-11-23"]
    );
    assert!(
        occurrences(
            "DTSTART:20261120;FREQ=DAILY;UNTIL=20261119",
            "2026-11-01",
            "2026-11-30"
        )
        .is_empty()
    );
    assert!(
        Rule::parse("DTSTART:20261120;FREQ=DAILY")
            .unwrap()
            .occurrences(day("2026-11-23"), day("2026-11-22"))
            .is_err()
    );
}

#[test]
fn serialization_uses_the_existing_daylight_field_order_and_spelling() {
    for raw in [
        "DTSTART:20261123;FREQ=DAILY",
        "DTSTART:20261118;FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE;UNTIL=20261231",
        "DTSTART:20260101;FREQ=MONTHLY;BYDAY=-1FR",
        "DTSTART:20260101;FREQ=MONTHLY;BYMONTHDAY=20",
    ] {
        let rule = Rule::parse(raw).unwrap();
        assert_eq!(rule.to_rrule(), raw);
        assert_eq!(Rule::parse(&rule.to_rrule()).unwrap(), rule);
    }
}

#[test]
fn invalid_or_unsupported_rules_never_acquire_a_silent_today_default() {
    for raw in [
        "FREQ=DAILY",
        "DTSTART:20261123",
        "DTSTART:20260229;FREQ=DAILY",
        "DTSTART:20261123;FREQ=HOURLY",
        "DTSTART:20261123;FREQ=DAILY;COUNT=5",
        "DTSTART:20261123;FREQ=DAILY;FREQ=WEEKLY",
        "DTSTART:20261123;FREQ=DAILY;INTERVAL=0",
        "DTSTART:20261123;FREQ=MONTHLY;BYMONTHDAY=0",
        "DTSTART:20261123;FREQ=MONTHLY;BYDAY=MO",
        "DTSTART:20261123;FREQ=MONTHLY;BYDAY=6MO",
        "DTSTART:20261123;FREQ=MONTHLY;BYDAY=1MO;BYMONTHDAY=1",
        "DTSTART:20261123;FREQ=DAILY;BYDAY=MO",
        "DTSTART:20261123;FREQ=WEEKLY;BYDAY=2MO",
        "DTSTART:20261123;FREQ=MONTHLY;BYDAY=🦀MO",
    ] {
        assert!(Rule::parse(raw).is_err(), "accepted {raw}");
    }
}

#[test]
fn large_unsigned_intervals_do_not_wrap_into_negative_year_intervals() {
    for frequency in ["DAILY", "WEEKLY", "MONTHLY", "YEARLY"] {
        let rule = Rule::parse(&format!(
            "DTSTART:20261123;FREQ={frequency};INTERVAL=4294967295"
        ))
        .unwrap();
        assert!(rule.occurs_on(day("2026-11-23")));
        assert!(!rule.occurs_on(day("2027-11-23")));
    }
}

#[test]
fn explicit_windows_are_not_silently_truncated_at_five_thousand_days() {
    let dates = Rule::parse("DTSTART:20000101;FREQ=DAILY")
        .unwrap()
        .occurrences(day("2000-01-01"), day("2015-01-01"))
        .unwrap();
    assert_eq!(dates.len(), 5480);
    assert_eq!(dates.last(), Some(&day("2015-01-01")));
}
