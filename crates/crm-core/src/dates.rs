//! Date-only parsing and formatting. Everything here is relative to an explicit
//! `today` so behavior is deterministic in tests and on every fresh install.

use chrono::{Datelike, Duration, NaiveDate, Weekday};

/// Parses what people type into a date field.
///
/// Accepted forms: ISO `2026-12-18`, US `12/18/2026` or `12/18`, month names
/// (`Dec 18`, `December 18 2026`), `today`, `tomorrow`, `yesterday`, weekday
/// names (`fri`, `next friday`; always the next occurrence after today), and
/// offsets (`+3`, `+3d`, `2w`, `-1d`, `+1m`).
pub fn parse_date_input(input: &str, today: NaiveDate) -> Option<NaiveDate> {
    let text = input.trim().to_ascii_lowercase();
    let text = text.trim_end_matches('.');
    if text.is_empty() {
        return None;
    }
    match text {
        "today" | "tod" | "now" => return Some(today),
        "tomorrow" | "tmrw" | "tmr" | "tom" => return today.succ_opt(),
        "yesterday" => return today.pred_opt(),
        _ => {}
    }
    if let Some(date) = parse_offset(text, today) {
        return Some(date);
    }
    let weekday_text = text.strip_prefix("next ").unwrap_or(text);
    if let Some(weekday) = parse_weekday(weekday_text) {
        return Some(next_weekday(today, weekday));
    }
    if let Ok(date) = NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        return Some(date);
    }
    if let Some(date) = parse_slashed(text, today) {
        return Some(date);
    }
    parse_month_name(text, today)
}

fn parse_offset(text: &str, today: NaiveDate) -> Option<NaiveDate> {
    let (sign, rest) = match text.as_bytes().first()? {
        b'+' => (1, &text[1..]),
        b'-' => (-1, &text[1..]),
        b'0'..=b'9' if text.ends_with(['d', 'w', 'm']) => (1, text),
        _ => return None,
    };
    let rest = rest.trim();
    let (number, unit) = match rest.char_indices().find(|(_, c)| !c.is_ascii_digit()) {
        Some((ix, _)) => (&rest[..ix], rest[ix..].trim()),
        None => (rest, "d"),
    };
    let amount: i64 = number.parse().ok()?;
    let amount = amount.checked_mul(sign)?;
    match unit {
        "d" | "day" | "days" => today.checked_add_signed(Duration::days(amount)),
        "w" | "wk" | "week" | "weeks" => today.checked_add_signed(Duration::weeks(amount)),
        "m" | "mo" | "month" | "months" => add_months(today, amount),
        _ => None,
    }
}

/// Adds calendar months, clamping the day to the end of the target month.
pub fn add_months(date: NaiveDate, months: i64) -> Option<NaiveDate> {
    let total = date.year() as i64 * 12 + date.month0() as i64 + months;
    let year = i32::try_from(total.div_euclid(12)).ok()?;
    let month = total.rem_euclid(12) as u32 + 1;
    let mut day = date.day();
    loop {
        if let Some(result) = NaiveDate::from_ymd_opt(year, month, day) {
            return Some(result);
        }
        day = day.checked_sub(1)?;
    }
}

fn parse_weekday(text: &str) -> Option<Weekday> {
    Some(match text {
        "mon" | "monday" => Weekday::Mon,
        "tue" | "tues" | "tuesday" => Weekday::Tue,
        "wed" | "weds" | "wednesday" => Weekday::Wed,
        "thu" | "thur" | "thurs" | "thursday" => Weekday::Thu,
        "fri" | "friday" => Weekday::Fri,
        "sat" | "saturday" => Weekday::Sat,
        "sun" | "sunday" => Weekday::Sun,
        _ => return None,
    })
}

/// The first `weekday` strictly after `today`.
pub fn next_weekday(today: NaiveDate, weekday: Weekday) -> NaiveDate {
    let current = today.weekday().num_days_from_monday() as i64;
    let target = weekday.num_days_from_monday() as i64;
    let mut delta = (target - current).rem_euclid(7);
    if delta == 0 {
        delta = 7;
    }
    today + Duration::days(delta)
}

fn parse_slashed(text: &str, today: NaiveDate) -> Option<NaiveDate> {
    let parts: Vec<&str> = text.split(['/', '-']).collect();
    let number = |s: &str| s.trim().parse::<u32>().ok();
    match parts.as_slice() {
        [month, day] => {
            let (month, day) = (number(month)?, number(day)?);
            upcoming_month_day(today, month, day)
        }
        [month, day, year] => {
            let (month, day, year) = (number(month)?, number(day)?, number(year)?);
            let year = if year < 100 { 2000 + year } else { year };
            NaiveDate::from_ymd_opt(i32::try_from(year).ok()?, month, day)
        }
        _ => None,
    }
}

/// A month/day without a year means the next time that date occurs, today included.
fn upcoming_month_day(today: NaiveDate, month: u32, day: u32) -> Option<NaiveDate> {
    let this_year = NaiveDate::from_ymd_opt(today.year(), month, day)?;
    if this_year >= today {
        Some(this_year)
    } else {
        NaiveDate::from_ymd_opt(today.year() + 1, month, day)
    }
}

fn parse_month_name(text: &str, today: NaiveDate) -> Option<NaiveDate> {
    let cleaned = text.replace(',', " ");
    let mut words = cleaned.split_whitespace();
    let month = month_number(words.next()?)?;
    let day: u32 = words
        .next()?
        .trim_end_matches(['s', 't', 'n', 'd', 'r', 'h'])
        .parse()
        .ok()?;
    match words.next() {
        Some(year) => NaiveDate::from_ymd_opt(year.parse().ok()?, month, day),
        None => upcoming_month_day(today, month, day),
    }
}

fn month_number(word: &str) -> Option<u32> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let prefix = word.get(..3)?;
    MONTHS
        .iter()
        .position(|m| *m == prefix)
        .map(|ix| ix as u32 + 1)
}

/// `Dec 18, 2026`
pub fn format_date(date: NaiveDate) -> String {
    date.format("%b %-d, %Y").to_string()
}

/// `Fri, Dec 18, 2026`
pub fn format_date_long(date: NaiveDate) -> String {
    date.format("%a, %b %-d, %Y").to_string()
}

/// A short phrase relative to today: `Today`, `Tomorrow`, `Yesterday`,
/// `In 3 days`, `2 days overdue`; falls back to the date for far values.
pub fn describe_relative(date: NaiveDate, today: NaiveDate) -> String {
    let days = (date - today).num_days();
    match days {
        0 => "Today".to_owned(),
        1 => "Tomorrow".to_owned(),
        -1 => "Yesterday".to_owned(),
        2..=6 => date.format("%A").to_string(),
        7..=13 => format!("In {days} days"),
        -6..=-2 => format!("{} days ago", -days),
        _ => format_date(date),
    }
}

/// The canonical text shown in an editable date field.
pub fn date_input_text(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    // Sunday
    const TODAY: (i32, u32, u32) = (2026, 12, 13);

    fn today() -> NaiveDate {
        d(TODAY.0, TODAY.1, TODAY.2)
    }

    #[test]
    fn keywords_and_offsets() {
        assert_eq!(parse_date_input("today", today()), Some(today()));
        assert_eq!(parse_date_input("Tomorrow", today()), Some(d(2026, 12, 14)));
        assert_eq!(parse_date_input("+3", today()), Some(d(2026, 12, 16)));
        assert_eq!(parse_date_input("+2w", today()), Some(d(2026, 12, 27)));
        assert_eq!(parse_date_input("-1d", today()), Some(d(2026, 12, 12)));
        assert_eq!(parse_date_input("10d", today()), Some(d(2026, 12, 23)));
        assert_eq!(
            parse_date_input("+1m", d(2027, 1, 31)),
            Some(d(2027, 2, 28))
        );
    }

    #[test]
    fn weekdays_are_strictly_after_today() {
        assert_eq!(parse_date_input("fri", today()), Some(d(2026, 12, 18)));
        assert_eq!(
            parse_date_input("next Friday", today()),
            Some(d(2026, 12, 18))
        );
        assert_eq!(parse_date_input("sun", today()), Some(d(2026, 12, 20)));
    }

    #[test]
    fn calendar_formats() {
        assert_eq!(
            parse_date_input("2027-01-15", today()),
            Some(d(2027, 1, 15))
        );
        assert_eq!(parse_date_input("1/15/2027", today()), Some(d(2027, 1, 15)));
        assert_eq!(parse_date_input("12/20", today()), Some(d(2026, 12, 20)));
        assert_eq!(parse_date_input("1/2", today()), Some(d(2027, 1, 2)));
        assert_eq!(parse_date_input("Jan 15", today()), Some(d(2027, 1, 15)));
        assert_eq!(
            parse_date_input("december 31, 2026", today()),
            Some(d(2026, 12, 31))
        );
    }

    #[test]
    fn rejects_invalid_dates() {
        assert_eq!(parse_date_input("2026-02-30", today()), None);
        assert_eq!(parse_date_input("13/45/2026", today()), None);
        assert_eq!(parse_date_input("someday", today()), None);
        assert_eq!(parse_date_input("", today()), None);
    }

    #[test]
    fn relative_descriptions() {
        assert_eq!(describe_relative(today(), today()), "Today");
        assert_eq!(describe_relative(d(2026, 12, 11), today()), "2 days ago");
        assert_eq!(describe_relative(d(2026, 12, 18), today()), "Friday");
        assert_eq!(format_date(d(2026, 12, 18)), "Dec 18, 2026");
    }
}
