use daylight_core::creation::{self, CaptureLabels, HabitDraft, parse_capture_labels};
use daylight_core::day::{Source, project_habits};
use daylight_core::habits::{HabitKind, RangePreset, parse_day};

#[test]
fn labels_preserve_unicode_digits_and_strip_only_the_role_marker() {
    assert_eq!(
        parse_capture_labels("chapter12, 日本語 +Apollo12 @café42 +工程24 @家\u{2003}2026"),
        CaptureLabels {
            tags: vec!["chapter12".into(), "日本語".into(), "2026".into()],
            projects: vec!["Apollo12".into(), "工程24".into()],
            contexts: vec!["café42".into(), "家".into()],
        }
    );
}

#[test]
fn labels_ignore_empty_and_prefix_only_tokens_and_deduplicate_stably_per_role() {
    assert_eq!(
        parse_capture_labels(", + @ ,\n\twork +work @work work +First +work @home @work Work"),
        CaptureLabels {
            tags: vec!["work".into(), "Work".into()],
            projects: vec!["work".into(), "First".into()],
            contexts: vec!["work".into(), "home".into()],
        }
    );
    assert_eq!(parse_capture_labels(" ,\t\n+ @"), CaptureLabels::default());
}

#[test]
fn habit_rows_expose_the_parsed_weekly_target_and_daily_normalization() {
    let today = parse_day("2026-11-26").unwrap();
    for (target, expected) in [(Some(3), Some(3)), (Some(7), None), (None, None)] {
        let created = creation::habit(
            "Walk",
            &HabitDraft {
                kind: HabitKind::Target { goal: 12.0 },
                starts_on: today,
                unit: Some("km".into()),
                target_days_per_week: target,
                body: String::new(),
            },
            today,
            "2026-11-26T12:00:00-05:00",
        )
        .unwrap();
        let snapshot = project_habits(
            &[Source::new(&created.filename, &created.document)],
            today,
            today,
            RangePreset::Week,
        )
        .unwrap();
        assert_eq!(snapshot.rows[0].target_days_per_week, expected);
        assert_eq!(snapshot.rows[0].unit.as_deref(), Some("km"));
    }
}
