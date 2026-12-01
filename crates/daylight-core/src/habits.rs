//! Habit calculations translated from DayLight's ViewService.ts and habits route.
//!
//! The denominator is elapsed calendar days clipped to DTSTART, scaled by the
//! weekly target. It is deliberately not a count of RRULE occurrences.

use chrono::{Datelike, Days, NaiveDate};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HabitKind {
    Check,
    Target { goal: f64 },
    Limit { goal: f64 },
}

/// Inputs from a parsed document. Unknown fields and source bytes remain the
/// document layer's responsibility; this is not a file serialization model.
#[derive(Clone, Debug, PartialEq)]
pub struct Habit {
    pub kind: HabitKind,
    pub recurring: bool,
    pub starts_on: Option<NaiveDate>,
    pub target_days_per_week: Option<u8>,
    pub complete_instances: BTreeSet<NaiveDate>,
    pub habit_entries: BTreeMap<NaiveDate, f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateRange {
    start: NaiveDate,
    end: NaiveDate,
}

impl DateRange {
    pub fn new(start: NaiveDate, end: NaiveDate) -> Result<Self, HabitError> {
        if start > end {
            return Err(HabitError::ReversedRange);
        }
        Ok(Self { start, end })
    }

    pub fn start(self) -> NaiveDate {
        self.start
    }

    pub fn end(self) -> NaiveDate {
        self.end
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangePreset {
    Week,
    Month,
    AllTime,
}

/// Sunday-based week, month-to-date, or earliest recurring-habit DTSTART to today.
/// The clock is an explicit input; a selected backfill day does not move the stats
/// range, matching the current habits route.
pub fn range_for(
    preset: RangePreset,
    today: NaiveDate,
    habits: &[Habit],
) -> Result<DateRange, HabitError> {
    let start = match preset {
        RangePreset::Week => today
            .checked_sub_days(Days::new(today.weekday().num_days_from_sunday().into()))
            .ok_or(HabitError::DateOutOfRange)?,
        RangePreset::Month => today.with_day(1).ok_or(HabitError::DateOutOfRange)?,
        RangePreset::AllTime => habits
            .iter()
            .filter(|habit| habit.recurring)
            .filter_map(|habit| habit.starts_on)
            .min()
            .unwrap_or(today)
            .min(today),
    };
    DateRange::new(start, today)
}

/// Parse a calendar key without routing it through a timestamp or time zone.
pub fn parse_day(text: &str) -> Result<NaiveDate, HabitError> {
    if text.len() != 10
        || !text.bytes().enumerate().all(|(index, byte)| {
            if index == 4 || index == 7 {
                byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        })
    {
        return Err(HabitError::InvalidDay(text.to_owned()));
    }
    NaiveDate::parse_from_str(text, "%Y-%m-%d").map_err(|_| HabitError::InvalidDay(text.to_owned()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionBand {
    Success,
    Warning,
    Error,
}

impl CompletionBand {
    pub fn from_rate(rate: f64) -> Self {
        if rate >= 0.85 {
            Self::Success
        } else if rate >= 0.70 {
            Self::Warning
        } else {
            Self::Error
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HabitStats {
    pub eligible_days: u64,
    pub completed_days: u64,
    pub expected_days: f64,
    pub rate: f64,
    pub band: CompletionBand,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HabitProjection {
    pub day: NaiveDate,
    pub value: Option<f64>,
    pub completed: bool,
    pub stats: HabitStats,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HabitError {
    InvalidDay(String),
    ReversedRange,
    DateOutOfRange,
    InvalidGoal,
    InvalidWeeklyTarget,
    NonFiniteEntry(NaiveDate),
}

impl fmt::Display for HabitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDay(day) => write!(f, "Invalid YYYY-MM-DD calendar date: {day}"),
            Self::ReversedRange => f.write_str("Statistics range starts after it ends"),
            Self::DateOutOfRange => f.write_str("Calendar range exceeds the supported dates"),
            Self::InvalidGoal => f.write_str("Numeric habit goal must be finite and positive"),
            Self::InvalidWeeklyTarget => f.write_str("Weekly habit target must be between 1 and 7"),
            Self::NonFiniteEntry(day) => write!(f, "Habit entry for {day} must be finite"),
        }
    }
}

impl std::error::Error for HabitError {}

impl Habit {
    /// Query only. Numeric completion ignores the compatibility completion ledger.
    pub fn project(&self, day: NaiveDate, range: DateRange) -> Result<HabitProjection, HabitError> {
        self.validate()?;
        let start = self.starts_on.unwrap_or(range.start).max(range.start);
        let mut eligible_days = 0;
        let mut completed_days = 0;
        if self.recurring && start <= range.end {
            let mut current = start;
            loop {
                eligible_days += 1;
                if self.completed_on(current) {
                    completed_days += 1;
                }
                if current == range.end {
                    break;
                }
                current = current.succ_opt().ok_or(HabitError::DateOutOfRange)?;
            }
        }
        let expected_days =
            eligible_days as f64 * (f64::from(self.target_days_per_week.unwrap_or(7)) / 7.0);
        let rate = if expected_days > 0.0 {
            (completed_days as f64 / expected_days).min(1.0)
        } else {
            0.0
        };
        Ok(HabitProjection {
            day,
            value: self.habit_entries.get(&day).copied(),
            completed: self.completed_on(day),
            stats: HabitStats {
                eligible_days,
                completed_days,
                expected_days,
                rate,
                band: CompletionBand::from_rate(rate),
            },
        })
    }

    fn completed_on(&self, day: NaiveDate) -> bool {
        match self.kind {
            HabitKind::Check => self.complete_instances.contains(&day),
            HabitKind::Target { goal } => self
                .habit_entries
                .get(&day)
                .is_some_and(|value| *value >= goal),
            HabitKind::Limit { goal } => self
                .habit_entries
                .get(&day)
                .is_some_and(|value| *value <= goal),
        }
    }

    fn validate(&self) -> Result<(), HabitError> {
        if let HabitKind::Target { goal } | HabitKind::Limit { goal } = self.kind
            && (!goal.is_finite() || goal <= 0.0)
        {
            return Err(HabitError::InvalidGoal);
        }
        if self
            .target_days_per_week
            .is_some_and(|days| !(1..=7).contains(&days))
        {
            return Err(HabitError::InvalidWeeklyTarget);
        }
        for (day, value) in &self.habit_entries {
            if !value.is_finite() {
                return Err(HabitError::NonFiniteEntry(*day));
            }
        }
        Ok(())
    }
}

/// Mean of per-habit rates, matching the current overall completion display.
pub fn overall_rate(projections: &[HabitProjection]) -> f64 {
    if projections.is_empty() {
        0.0
    } else {
        projections.iter().map(|p| p.stats.rate).sum::<f64>() / projections.len() as f64
    }
}
