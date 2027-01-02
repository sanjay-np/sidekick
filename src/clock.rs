//! The time as the user reads it: seconds since 1970 on one side, the local day and hour on the other.

use std::time::{SystemTime, UNIX_EPOCH};

const DAYS: [&str; 7] =
    ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// A moment on the wall clock here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Local {
    pub year: i32,
    /// 1 to 12.
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    weekday: usize,
}

pub fn now() -> i64 {
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    i64::try_from(time.as_secs()).unwrap_or(i64::MAX)
}

/// None if the system can't tell.
pub fn local(time: i64) -> Option<Local> {
    let time = libc::time_t::try_from(time).ok()?;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: both pointers are valid, and all zero is a valid `tm`.
    let tm = unsafe {
        if libc::localtime_r(&time, tm.as_mut_ptr()).is_null() {
            return None;
        }
        tm.assume_init()
    };
    Some(Local {
        year: tm.tm_year + 1900,
        month: u32::try_from(tm.tm_mon + 1).ok()?,
        day: u32::try_from(tm.tm_mday).ok()?,
        hour: u32::try_from(tm.tm_hour).ok()?,
        minute: u32::try_from(tm.tm_min).ok()?,
        weekday: usize::try_from(tm.tm_wday).ok().filter(|day| *day < 7)?,
    })
}

/// When the clock here shows that. None for a day that doesn't exist, such as 31 April.
pub fn moment(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> Option<i64> {
    let time = at(year, month, day, hour, minute)?;
    local(time).is_some_and(|got| (got.month, got.day) == (month, day)).then_some(time)
}

/// The same, but a day past the end of the month is one of the next.
fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> Option<i64> {
    if !(1..=12).contains(&month) || hour > 23 || minute > 59 {
        return None;
    }
    // SAFETY: all zero is a valid `tm`.
    let mut tm = unsafe { std::mem::zeroed::<libc::tm>() };
    tm.tm_year = year.checked_sub(1900)?;
    tm.tm_mon = i32::try_from(month).ok()? - 1;
    tm.tm_mday = i32::try_from(day).ok()?;
    tm.tm_hour = i32::try_from(hour).ok()?;
    tm.tm_min = i32::try_from(minute).ok()?;
    // The system knows whether it is summer time then.
    tm.tm_isdst = -1;
    // SAFETY: the pointer is valid.
    let time = unsafe { libc::mktime(&mut tm) };
    (time != -1).then_some(time as i64)
}

/// The next time the clock here shows that, later than `now`.
pub fn next(hour: u32, minute: u32, now: i64) -> Option<i64> {
    let today = local(now)?;
    let on = |day| at(today.year, today.month, day, hour, minute);
    on(today.day).filter(|time| *time > now).or_else(|| on(today.day + 1))
}

/// The day `days` after the one `now` is in, at that hour.
pub fn in_days(days: u32, hour: u32, minute: u32, now: i64) -> Option<i64> {
    let today = local(now)?;
    at(today.year, today.month, today.day + days, hour, minute)
}

/// In words, as short as it can be said at `now`: "15:30", "tomorrow 09:00", "Mon 4 Jan 09:00".
pub fn tell(time: i64, now: i64) -> String {
    let (Some(then), Some(today)) = (local(time), local(now)) else { return "some time".into() };
    let hour = format!("{:02}:{:02}", then.hour, then.minute);
    let date = |day: Local| (day.year, day.month, day.day);
    if date(then) == date(today) {
        return hour;
    }
    if in_days(1, 12, 0, now).and_then(local).is_some_and(|next| date(next) == date(then)) {
        return format!("tomorrow {hour}");
    }
    let year = if then.year == today.year { String::new() } else { format!(" {}", then.year) };
    let (day, month) = (&DAYS[then.weekday][..3], &MONTHS[then.month as usize - 1][..3]);
    format!("{day} {} {month}{year} {hour}", then.day)
}

/// "Saturday 2 January 2027, 12:10".
pub fn tell_all(time: i64) -> String {
    let Some(then) = local(time) else { return "unknown".into() };
    let (day, month) = (DAYS[then.weekday], MONTHS[then.month as usize - 1]);
    format!("{day} {} {month} {}, {:02}:{:02}", then.day, then.year, then.hour, then.minute)
}

/// The minute of the day here, or None if the system can't tell.
pub fn minute_of_day() -> Option<u32> {
    local(now()).map(|time| time.hour * 60 + time.minute)
}

/// "12 minutes", "1 hour", "2 h 5 min". Less than a minute is one.
pub fn span(seconds: f64) -> String {
    let minutes = (seconds / 60.0).round().max(1.0) as i64;
    match (minutes / 60, minutes % 60) {
        (0, 1) => "1 minute".into(),
        (0, minutes) => format!("{minutes} minutes"),
        (1, 0) => "1 hour".into(),
        (hours, 0) => format!("{hours} hours"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Whatever the time zone of the computer that runs them: all days are built from local ones.
    fn day(hour: u32, minute: u32) -> i64 {
        moment(2027, 1, 2, hour, minute).unwrap()
    }

    #[test]
    fn there_and_back() {
        let time = local(day(12, 10)).unwrap();
        assert_eq!((time.year, time.month, time.day), (2027, 1, 2));
        assert_eq!((time.hour, time.minute), (12, 10));
        assert!(minute_of_day().unwrap() < 24 * 60);
        for (month, day, hour, minute) in
            [(2, 30, 9, 0), (4, 31, 9, 0), (13, 1, 9, 0), (0, 1, 9, 0)]
        {
            assert_eq!(moment(2027, month, day, hour, minute), None, "{month}-{day}");
        }
        assert_eq!(moment(2027, 1, 2, 24, 0), None);
        assert_eq!(moment(2027, 1, 2, 9, 60), None);
    }

    #[test]
    fn the_next_time_the_clock_shows_it() {
        let now = day(12, 10);
        assert_eq!(next(15, 30, now), Some(day(15, 30)));
        assert_eq!(next(12, 10, now), moment(2027, 1, 3, 12, 10), "not now");
        assert_eq!(next(9, 0, now), moment(2027, 1, 3, 9, 0));
        let last = moment(2027, 1, 31, 23, 0).unwrap();
        assert_eq!(next(7, 5, last), moment(2027, 2, 1, 7, 5));
        assert_eq!(in_days(2, 9, 0, last), moment(2027, 2, 2, 9, 0));
    }

    #[test]
    fn told_as_short_as_possible() {
        let now = day(12, 10);
        assert_eq!(tell(day(15, 5), now), "15:05");
        assert_eq!(tell(moment(2027, 1, 3, 9, 0).unwrap(), now), "tomorrow 09:00");
        assert_eq!(tell(moment(2027, 1, 4, 9, 0).unwrap(), now), "Mon 4 Jan 09:00");
        assert_eq!(tell(moment(2028, 1, 4, 9, 0).unwrap(), now), "Tue 4 Jan 2028 09:00");
        assert_eq!(tell_all(now), "Saturday 2 January 2027, 12:10");
        let spans = [5.0, 60.0, 720.0, 3600.0, 7200.0, 7500.0].map(span);
        assert_eq!(spans, ["1 minute", "1 minute", "12 minutes", "1 hour", "2 hours", "2 h 5 min"]);
    }
}
