//! When a job fires: a five-field cron expression, a fixed interval, or one date. All times are seconds since the epoch and
//! the cron fields are read in UTC (a person in another zone says the hour in UTC, and the tool says so).

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

/// The shortest interval, in seconds: the scheduler looks every few seconds, and a job every second is a mistake.
pub(crate) const MIN_INTERVAL: u64 = 60;

/// How far ahead a cron expression is searched, in days (a 29th of February is found).
const SEARCH_DAYS: u64 = 366 * 5;

/// When a job fires.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Trigger {
    /// A five-field cron expression (minute hour day-of-month month day-of-week), in UTC.
    Cron {
        /// The expression as written.
        expr: String,
    },
    /// Every `seconds`, the first time one interval after the job was made.
    Every {
        /// The interval.
        seconds: u64,
    },
    /// Once, at `at`.
    Once {
        /// Seconds since the epoch.
        at: u64,
    },
}

impl Trigger {
    /// A trigger from the fields the tools take: a cron expression, an interval (`30m`, `24h`, `1h30m`, `2d`) or a date
    /// (`2026-07-01T09:00:00Z`).
    ///
    /// # Errors
    ///
    /// The kind is unknown, the field it needs is missing or does not parse.
    pub fn parse(kind: &str, cron: Option<&str>, interval: Option<&str>, run_at: Option<&str>) -> Result<Self, String> {
        match kind {
            "cron" => {
                let expr = cron.ok_or("`cron` is required for a cron trigger")?.trim().to_owned();
                Cron::parse(&expr)?;
                Ok(Self::Cron { expr })
            }
            "interval" => {
                let text = interval.ok_or("`interval` is required for an interval trigger")?;
                Ok(Self::Every {
                    seconds: parse_interval(text)?,
                })
            }
            "once" => {
                let text = run_at.ok_or("`run_at` is required for a once trigger")?;
                Ok(Self::Once { at: parse_time(text)? })
            }
            other => Err(format!("`{other}` is not a trigger type: use cron, interval or once")),
        }
    }

    /// The first time after `after` the trigger fires; `None` when it never will (a date in the past, an expression that
    /// matches no day).
    #[must_use]
    pub fn next_after(&self, after: u64) -> Option<u64> {
        match self {
            Self::Cron { expr } => Cron::parse(expr).ok()?.next_after(after),
            Self::Every { seconds } => Some(after + seconds),
            Self::Once { at } => (*at > after).then_some(*at),
        }
    }

    /// A short description for a list.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::Cron { expr } => format!("cron `{expr}` (UTC)"),
            Self::Every { seconds } => format!("every {}", show_interval(*seconds)),
            Self::Once { at } => format!("once at {}", show_time(*at)),
        }
    }
}

/// An interval written as the model writes one: a sequence of number and unit, `1h30m`, `90s`, `2d`.
///
/// # Errors
///
/// The text is not such a sequence, or the total is under [`MIN_INTERVAL`].
pub(crate) fn parse_interval(text: &str) -> Result<u64, String> {
    let mut total = 0_u64;
    let mut number = String::new();
    for c in text.trim().chars() {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        let unit = match c {
            's' => 1,
            'm' => 60,
            'h' => 3600,
            'd' => 86_400,
            _ => {
                return Err(format!(
                    "`{text}` is not an interval: write it like 30m, 24h, 1h30m or 2d"
                ));
            }
        };
        let value: u64 = number
            .parse()
            .map_err(|_| format!("`{text}` is not an interval: write it like 30m, 24h, 1h30m or 2d"))?;
        number.clear();
        total = total.saturating_add(value.saturating_mul(unit));
    }
    if !number.is_empty() || total == 0 {
        return Err(format!(
            "`{text}` is not an interval: write it like 30m, 24h, 1h30m or 2d"
        ));
    }
    if total < MIN_INTERVAL {
        return Err(format!("an interval is at least {MIN_INTERVAL} seconds"));
    }
    Ok(total)
}

fn show_interval(seconds: u64) -> String {
    let (d, h, m, s) = (
        seconds / 86_400,
        seconds % 86_400 / 3600,
        seconds % 3600 / 60,
        seconds % 60,
    );
    let mut text = String::new();
    for (value, unit) in [(d, 'd'), (h, 'h'), (m, 'm'), (s, 's')] {
        if value > 0 {
            let _ = write!(text, "{value}{unit}");
        }
    }
    text
}

/// A date and time as RFC 3339 (`2026-07-01T09:00:00Z`, `2026-07-01T09:00+02:00`; without a zone, UTC), in seconds since
/// the epoch.
///
/// # Errors
///
/// The text is not a date and time.
pub(crate) fn parse_time(text: &str) -> Result<u64, String> {
    let bad = || format!("`{text}` is not a date and time: write it like 2026-07-01T09:00:00Z");
    let text = text.trim();
    let (date, rest) = text.split_once(['T', ' ']).ok_or_else(bad)?;
    let mut parts = date.split('-');
    let next = |parts: &mut std::str::Split<'_, char>| parts.next().and_then(|p| p.parse::<i64>().ok());
    let (year, month, day) = (
        next(&mut parts).ok_or_else(bad)?,
        next(&mut parts).ok_or_else(bad)?,
        next(&mut parts).ok_or_else(bad)?,
    );
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || year < 1970 {
        return Err(bad());
    }
    let (clock, offset) = match rest.find(['Z', 'z', '+']) {
        Some(at) => {
            let sign_at = rest[at..].starts_with(['Z', 'z']);
            let offset = if sign_at {
                0
            } else {
                parse_offset(&rest[at + 1..]).ok_or_else(bad)?
            };
            (&rest[..at], offset)
        }
        None => match rest.rfind('-') {
            Some(at) => (&rest[..at], -parse_offset(&rest[at + 1..]).ok_or_else(bad)?),
            None => (rest, 0),
        },
    };
    let mut fields = clock.split(':');
    let hour: i64 = fields.next().and_then(|p| p.parse().ok()).ok_or_else(bad)?;
    let minute: i64 = fields.next().and_then(|p| p.parse().ok()).ok_or_else(bad)?;
    let second: i64 = fields
        .next()
        .map_or(Some(0), |p| p.split('.').next().and_then(|s| s.parse().ok()))
        .ok_or_else(bad)?;
    if !(0..24).contains(&hour) || !(0..60).contains(&minute) || !(0..61).contains(&second) {
        return Err(bad());
    }
    let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second - offset;
    u64::try_from(seconds).map_err(|_| bad())
}

/// `hh:mm` or `hhmm` as seconds.
fn parse_offset(text: &str) -> Option<i64> {
    let (h, m) = text.split_once(':').unwrap_or((text.get(..2)?, text.get(2..)?));
    let h: i64 = h.parse().ok()?;
    let m: i64 = if m.is_empty() { 0 } else { m.parse().ok()? };
    Some(h * 3600 + m * 60)
}

/// A date and time for people: `2026-07-01 09:00 UTC`.
#[must_use]
pub(crate) fn show_time(seconds: u64) -> String {
    let (year, month, day) = civil_from_days(i64::try_from(seconds / 86_400).unwrap_or(0));
    let rest = seconds % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        rest / 3600,
        rest % 3600 / 60
    )
}

/// Days since 1970-01-01 of a civil date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// A parsed cron expression: one bit per allowed value of each field.
#[derive(Debug, PartialEq, Eq)]
struct Cron {
    minute: u64,
    hour: u64,
    day: u64,
    month: u64,
    weekday: u64,
    /// The day and the weekday fields were both restricted: a day matches when either does (as in Vixie cron).
    either_day: bool,
}

impl Cron {
    fn parse(expr: &str) -> Result<Self, String> {
        let fields: Vec<&str> = expr.split_whitespace().collect();
        let [minute, hour, day, month, weekday] = fields[..] else {
            return Err(format!(
                "`{expr}` is not a cron expression: it has five fields (minute hour day-of-month month day-of-week)"
            ));
        };
        let mut weekdays = field(weekday, 0, 7, "day-of-week")?;
        if weekdays & (1 << 7) != 0 {
            weekdays = weekdays & !(1 << 7) | 1;
        }
        Ok(Self {
            minute: field(minute, 0, 59, "minute")?,
            hour: field(hour, 0, 23, "hour")?,
            day: field(day, 1, 31, "day-of-month")?,
            month: field(month, 1, 12, "month")?,
            weekday: weekdays,
            either_day: !day.starts_with('*') && !weekday.starts_with('*'),
        })
    }

    fn day_matches(&self, days: i64) -> bool {
        let (_, month, day) = civil_from_days(days);
        if self.month & (1 << month) == 0 {
            return false;
        }
        let weekday = (days + 4).rem_euclid(7);
        let by_day = self.day & (1 << day) != 0;
        let by_weekday = self.weekday & (1 << weekday) != 0;
        if self.either_day {
            by_day || by_weekday
        } else {
            by_day && by_weekday
        }
    }

    fn next_after(&self, after: u64) -> Option<u64> {
        let start = (after / 60 + 1) * 60;
        let first_day = start / 86_400;
        for day in first_day..first_day + SEARCH_DAYS {
            if !self.day_matches(i64::try_from(day).ok()?) {
                continue;
            }
            let from = if day == first_day { start - day * 86_400 } else { 0 };
            for minute_of_day in (from / 60)..1440 {
                let (hour, minute) = (minute_of_day / 60, minute_of_day % 60);
                if self.hour & (1 << hour) != 0 && self.minute & (1 << minute) != 0 {
                    return Some(day * 86_400 + minute_of_day * 60);
                }
            }
        }
        None
    }
}

/// One cron field as a set of values: `*`, a number, a range `a-b`, a list `a,b`, and `/step` on a star or a range.
fn field(text: &str, low: u64, high: u64, name: &str) -> Result<u64, String> {
    let bad = || format!("`{text}` is not valid for the cron field {name} ({low} to {high})");
    let mut set = 0_u64;
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((range, step)) => (range, step.parse::<u64>().ok().filter(|s| *s > 0).ok_or_else(bad)?),
            None => (part, 1),
        };
        let (from, to) = if range == "*" {
            (low, high)
        } else if let Some((a, b)) = range.split_once('-') {
            (a.parse().map_err(|_| bad())?, b.parse().map_err(|_| bad())?)
        } else {
            let value: u64 = range.parse().map_err(|_| bad())?;
            (value, if part.contains('/') { high } else { value })
        };
        if from < low || to > high || from > to {
            return Err(bad());
        }
        let mut value = from;
        while value <= to {
            set |= 1 << value;
            value += step;
        }
    }
    Ok(set)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> u64 {
        parse_time(text).unwrap()
    }

    #[test]
    fn dates_are_read_with_their_zone() {
        assert_eq!(at("1970-01-01T00:00:00Z"), 0);
        assert_eq!(at("2026-07-01T09:00:00Z"), 1_782_896_400);
        assert_eq!(at("2026-07-01T09:00:00"), at("2026-07-01T09:00:00Z"));
        assert_eq!(at("2026-07-01T11:00+02:00"), at("2026-07-01T09:00:00Z"));
        assert_eq!(at("2026-07-01T04:00:00-05:00"), at("2026-07-01T09:00:00Z"));
        assert!(parse_time("tomorrow").is_err());
        assert!(parse_time("2026-13-01T00:00:00Z").is_err());
    }

    #[test]
    fn intervals_are_read_like_durations() {
        assert_eq!(parse_interval("30m"), Ok(1800));
        assert_eq!(parse_interval("1h30m"), Ok(5400));
        assert_eq!(parse_interval("2d"), Ok(172_800));
        assert!(parse_interval("10s").is_err(), "under a minute");
        assert!(parse_interval("30").is_err());
        assert!(parse_interval("abc").is_err());
        assert_eq!(show_interval(5400), "1h30m");
    }

    #[test]
    fn a_cron_finds_the_next_matching_minute() {
        let every_day = Trigger::parse("cron", Some("30 8 * * *"), None, None).unwrap();
        assert_eq!(
            every_day.next_after(at("2026-07-01T08:29:59Z")),
            Some(at("2026-07-01T08:30:00Z"))
        );
        assert_eq!(
            every_day.next_after(at("2026-07-01T08:30:00Z")),
            Some(at("2026-07-02T08:30:00Z"))
        );
        let steps = Trigger::parse("cron", Some("*/15 * * * *"), None, None).unwrap();
        assert_eq!(
            steps.next_after(at("2026-07-01T10:01:00Z")),
            Some(at("2026-07-01T10:15:00Z"))
        );
        // 2026-07-01 is a Wednesday: weekdays at 9 o'clock skip the weekend.
        let weekdays = Trigger::parse("cron", Some("0 9 * * 1-5"), None, None).unwrap();
        assert_eq!(
            weekdays.next_after(at("2026-07-03T09:00:00Z")),
            Some(at("2026-07-06T09:00:00Z"))
        );
        // Sunday is 0 or 7.
        let sunday = Trigger::parse("cron", Some("0 0 * * 7"), None, None).unwrap();
        assert_eq!(
            sunday.next_after(at("2026-07-01T00:00:00Z")),
            Some(at("2026-07-05T00:00:00Z"))
        );
        // a day and a weekday together: either one.
        let either = Trigger::parse("cron", Some("0 0 1 * 1"), None, None).unwrap();
        assert_eq!(
            either.next_after(at("2026-07-01T00:00:00Z")),
            Some(at("2026-07-06T00:00:00Z"))
        );
        // the 29th of February is found years ahead
        let leap = Trigger::parse("cron", Some("0 0 29 2 *"), None, None).unwrap();
        assert_eq!(
            leap.next_after(at("2026-07-01T00:00:00Z")),
            Some(at("2028-02-29T00:00:00Z"))
        );
    }

    #[test]
    fn bad_expressions_say_what_is_wrong() {
        for expr in [
            "* * * *",
            "60 * * * *",
            "* 24 * * *",
            "* * 0 * *",
            "a * * * *",
            "*/0 * * * *",
        ] {
            assert!(Trigger::parse("cron", Some(expr), None, None).is_err(), "{expr}");
        }
        assert!(Trigger::parse("cron", None, None, None).is_err());
        assert!(Trigger::parse("weekly", None, None, None).is_err());
    }

    #[test]
    fn an_interval_and_a_date_fire_once_in_the_future() {
        let every = Trigger::Every { seconds: 600 };
        assert_eq!(every.next_after(1000), Some(1600));
        let once = Trigger::parse("once", None, None, Some("2026-07-01T09:00:00Z")).unwrap();
        assert_eq!(
            once.next_after(at("2026-07-01T08:00:00Z")),
            Some(at("2026-07-01T09:00:00Z"))
        );
        assert_eq!(once.next_after(at("2026-07-01T09:00:00Z")), None);
        assert_eq!(once.describe(), "once at 2026-07-01 09:00 UTC");
    }
}
