//! DayLight's small RRULE dialect, transliterated from day-kot's Rule.
//! Calendar-day arithmetic avoids the TypeScript elapsed-time/DST false friend.
use chrono::{Datelike, Days, Months, NaiveDate, Weekday};
use std::collections::BTreeMap;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frequency {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    start: NaiveDate,
    frequency: Frequency,
    interval: u32,
    weekdays: Vec<Weekday>,
    month_day: Option<u32>,
    nth_weekday: Option<(i8, Weekday)>,
    until: Option<NaiveDate>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleError(pub String);

impl fmt::Display for RuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Invalid recurrence: {}", self.0)
    }
}
impl std::error::Error for RuleError {}

impl Rule {
    pub fn parse(raw: &str) -> Result<Self, RuleError> {
        let mut fields = BTreeMap::new();
        for part in raw.split(';') {
            let (key, value) = part
                .split_once([':', '='])
                .ok_or_else(|| RuleError("expected key/value fields".into()))?;
            if !matches!(
                key,
                "DTSTART" | "FREQ" | "INTERVAL" | "BYDAY" | "BYMONTHDAY" | "UNTIL"
            ) {
                return Err(RuleError(format!("unsupported field {key}")));
            }
            if value.is_empty() || fields.insert(key, value).is_some() {
                return Err(RuleError(format!("empty or duplicate field {key}")));
            }
        }
        let start = compact_date(
            fields
                .get("DTSTART")
                .copied()
                .ok_or_else(|| RuleError("DTSTART is required".into()))?,
        )?;
        let frequency = match fields.get("FREQ").copied() {
            Some("DAILY") => Frequency::Daily,
            Some("WEEKLY") => Frequency::Weekly,
            Some("MONTHLY") => Frequency::Monthly,
            Some("YEARLY") => Frequency::Yearly,
            _ => {
                return Err(RuleError(
                    "supported frequencies are DAILY, WEEKLY, MONTHLY and YEARLY".into(),
                ));
            }
        };
        let interval = fields
            .get("INTERVAL")
            .map_or(Ok(1), |value| value.parse::<u32>())
            .map_err(|_| RuleError("invalid interval".into()))?;
        if interval == 0 {
            return Err(RuleError("interval must be positive".into()));
        }
        let mut weekdays = Vec::new();
        let mut nth_weekday = None;
        if let Some(byday) = fields.get("BYDAY") {
            match frequency {
                Frequency::Weekly => {
                    for day in byday.split(',') {
                        weekdays.push(weekday(day)?);
                    }
                }
                Frequency::Monthly => {
                    if !byday.is_ascii() || byday.len() < 3 {
                        return Err(RuleError(
                            "monthly BYDAY requires one ordinal weekday".into(),
                        ));
                    }
                    let (nth, day) = byday.split_at(byday.len() - 2);
                    let nth = nth
                        .parse::<i8>()
                        .map_err(|_| RuleError("invalid ordinal weekday".into()))?;
                    if !matches!(nth, -1 | 1..=5) {
                        return Err(RuleError("ordinal must be 1–5 or -1".into()));
                    }
                    nth_weekday = Some((nth, weekday(day)?));
                }
                _ => {
                    return Err(RuleError(
                        "BYDAY requires weekly or monthly frequency".into(),
                    ));
                }
            }
        }
        let month_day = fields
            .get("BYMONTHDAY")
            .map(|value| value.parse::<u32>())
            .transpose()
            .map_err(|_| RuleError("invalid month day".into()))?;
        if let Some(day) = month_day
            && (frequency != Frequency::Monthly
                || !(1..=31).contains(&day)
                || nth_weekday.is_some())
        {
            return Err(RuleError(
                "BYMONTHDAY requires monthly frequency, day 1–31 and no BYDAY".into(),
            ));
        }
        let until = fields
            .get("UNTIL")
            .map(|value| compact_date(value))
            .transpose()?;
        Ok(Self {
            start,
            frequency,
            interval,
            weekdays,
            month_day,
            nth_weekday,
            until,
        })
    }

    pub fn start(&self) -> NaiveDate {
        self.start
    }
    pub fn until(&self) -> Option<NaiveDate> {
        self.until
    }
    pub fn frequency(&self) -> Frequency {
        self.frequency
    }

    /// First matching date within the file format's four-digit calendar domain.
    /// Jump eligible periods instead of walking every day of a large interval.
    pub fn next_on_or_after(&self, from: NaiveDate) -> Option<NaiveDate> {
        let from = from.max(self.start);
        let maximum = NaiveDate::from_ymd_opt(9999, 12, 31)?;
        let end = self.until.map_or(maximum, |until| until.min(maximum));
        if from > end {
            return None;
        }
        let interval = u64::from(self.interval);
        if self.frequency == Frequency::Daily {
            let elapsed = (from - self.start).num_days() as u64;
            let steps = elapsed.div_ceil(interval) * interval;
            let next = self.start.checked_add_days(Days::new(steps))?;
            return (next <= end).then_some(next);
        }
        let mut period = match self.frequency {
            Frequency::Weekly => {
                let weeks = (from - self.start).num_days() as u64 / 7;
                self.start
                    .checked_add_days(Days::new(weeks / interval * interval * 7))?
            }
            Frequency::Monthly => {
                let months = (i64::from(from.year() - self.start.year()) * 12
                    + i64::from(from.month())
                    - i64::from(self.start.month())) as u64;
                self.start.with_day(1)?.checked_add_months(Months::new(
                    u32::try_from(months / interval * interval).ok()?,
                ))?
            }
            Frequency::Yearly => {
                let years = (from.year() - self.start.year()) as u64;
                let year = i64::from(self.start.year()) + (years / interval * interval) as i64;
                NaiveDate::from_ymd_opt(i32::try_from(year).ok()?, 1, 1)?
            }
            Frequency::Daily => unreachable!(),
        };
        while period <= end {
            let period_end = match self.frequency {
                Frequency::Weekly => period.checked_add_days(Days::new(6))?,
                Frequency::Monthly => period.checked_add_months(Months::new(1))?.pred_opt()?,
                Frequency::Yearly => NaiveDate::from_ymd_opt(period.year(), 12, 31)?,
                Frequency::Daily => unreachable!(),
            }
            .min(end);
            let mut candidate = period.max(from);
            while candidate <= period_end {
                if self.occurs_on(candidate) {
                    return Some(candidate);
                }
                if candidate == period_end {
                    break;
                }
                candidate = candidate.succ_opt()?;
            }
            period = match self.frequency {
                Frequency::Weekly => period.checked_add_days(Days::new(interval * 7))?,
                Frequency::Monthly => period.checked_add_months(Months::new(self.interval))?,
                Frequency::Yearly => {
                    let year = i64::from(period.year()) + i64::from(self.interval);
                    if year > 9999 {
                        return None;
                    }
                    NaiveDate::from_ymd_opt(i32::try_from(year).ok()?, 1, 1)?
                }
                Frequency::Daily => unreachable!(),
            };
        }
        None
    }

    pub fn occurs_on(&self, day: NaiveDate) -> bool {
        if day < self.start || self.until.is_some_and(|until| day > until) {
            return false;
        }
        let elapsed = (day - self.start).num_days();
        match self.frequency {
            Frequency::Daily => elapsed % i64::from(self.interval) == 0,
            Frequency::Weekly => {
                elapsed / 7 % i64::from(self.interval) == 0
                    && if self.weekdays.is_empty() {
                        day.weekday() == self.start.weekday()
                    } else {
                        self.weekdays.contains(&day.weekday())
                    }
            }
            Frequency::Monthly => {
                let months = i64::from(day.year() - self.start.year()) * 12
                    + i64::from(day.month())
                    - i64::from(self.start.month());
                months % i64::from(self.interval) == 0
                    && match self.nth_weekday {
                        Some((nth, weekday)) => {
                            day.weekday() == weekday
                                && if nth == -1 {
                                    day.checked_add_days(Days::new(7))
                                        .is_none_or(|next| next.month() != day.month())
                                } else {
                                    (day.day() - 1) / 7 + 1 == nth as u32
                                }
                        }
                        None => day.day() == self.month_day.unwrap_or(self.start.day()),
                    }
            }
            Frequency::Yearly => {
                i64::from(day.year() - self.start.year()) % i64::from(self.interval) == 0
                    && day.month() == self.start.month()
                    && day.day() == self.start.day()
            }
        }
    }

    pub fn occurrences(
        &self,
        start: NaiveDate,
        end: NaiveDate,
    ) -> Result<Vec<NaiveDate>, RuleError> {
        if start > end {
            return Err(RuleError("window starts after it ends".into()));
        }
        let mut current = start.max(self.start);
        let end = self.until.map_or(end, |until| end.min(until));
        let mut result = Vec::new();
        while current <= end {
            if self.occurs_on(current) {
                result.push(current);
            }
            if current == end {
                break;
            }
            current = current
                .succ_opt()
                .ok_or_else(|| RuleError("calendar overflow".into()))?;
        }
        Ok(result)
    }

    pub fn to_rrule(&self) -> String {
        let frequency = match self.frequency {
            Frequency::Daily => "DAILY",
            Frequency::Weekly => "WEEKLY",
            Frequency::Monthly => "MONTHLY",
            Frequency::Yearly => "YEARLY",
        };
        let mut parts = vec![
            format!("DTSTART:{}", self.start.format("%Y%m%d")),
            format!("FREQ={frequency}"),
        ];
        if self.interval > 1 {
            parts.push(format!("INTERVAL={}", self.interval));
        }
        if !self.weekdays.is_empty() {
            parts.push(format!(
                "BYDAY={}",
                self.weekdays
                    .iter()
                    .map(|day| weekday_code(*day))
                    .collect::<Vec<_>>()
                    .join(",")
            ));
        }
        if let Some((nth, day)) = self.nth_weekday {
            parts.push(format!("BYDAY={nth}{}", weekday_code(day)));
        }
        if let Some(day) = self.month_day {
            parts.push(format!("BYMONTHDAY={day}"));
        }
        if let Some(until) = self.until {
            parts.push(format!("UNTIL={}", until.format("%Y%m%d")));
        }
        parts.join(";")
    }
}

fn compact_date(text: &str) -> Result<NaiveDate, RuleError> {
    if text.len() != 8 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(RuleError("dates must be YYYYMMDD".into()));
    }
    NaiveDate::parse_from_str(text, "%Y%m%d").map_err(|_| RuleError(format!("invalid date {text}")))
}

fn weekday(text: &str) -> Result<Weekday, RuleError> {
    match text {
        "MO" => Ok(Weekday::Mon),
        "TU" => Ok(Weekday::Tue),
        "WE" => Ok(Weekday::Wed),
        "TH" => Ok(Weekday::Thu),
        "FR" => Ok(Weekday::Fri),
        "SA" => Ok(Weekday::Sat),
        "SU" => Ok(Weekday::Sun),
        _ => Err(RuleError(format!("invalid weekday {text}"))),
    }
}

fn weekday_code(day: Weekday) -> &'static str {
    match day {
        Weekday::Mon => "MO",
        Weekday::Tue => "TU",
        Weekday::Wed => "WE",
        Weekday::Thu => "TH",
        Weekday::Fri => "FR",
        Weekday::Sat => "SA",
        Weekday::Sun => "SU",
    }
}
