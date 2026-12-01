//! How a day reads everywhere in the UI (John, 2026-11-29): the current day
//! is "Today", the day before is "Yesterday", and every other day is a date
//! such as "Thu Nov 26". No relative offsets like "+3d" or "tomorrow".
use chrono::NaiveDate;

pub fn day_name(day: NaiveDate, today: NaiveDate) -> String {
    match (today - day).num_days() {
        0 => "Today".to_owned(),
        1 => "Yesterday".to_owned(),
        _ => day.format("%a %b %-d").to_string(),
    }
}

/// Same rule for an ISO `YYYY-MM-DD` string from the protocol; unparseable
/// text is shown as-is.
pub fn iso_day_name(iso: &str, today: NaiveDate) -> String {
    NaiveDate::parse_from_str(iso, "%Y-%m-%d")
        .map(|day| day_name(day, today))
        .unwrap_or_else(|_| iso.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn today_yesterday_then_dates() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 29).unwrap();
        assert_eq!(day_name(today, today), "Today");
        assert_eq!(day_name(today.pred_opt().unwrap(), today), "Yesterday");
        assert_eq!(
            day_name(NaiveDate::from_ymd_opt(2026, 11, 26).unwrap(), today),
            "Thu Nov 26"
        );
        assert_eq!(day_name(today.succ_opt().unwrap(), today), "Mon Nov 30");
        assert_eq!(iso_day_name("2026-11-28", today), "Yesterday");
        assert_eq!(iso_day_name("not a date", today), "not a date");
    }
}
