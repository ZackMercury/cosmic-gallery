//! Calendar helpers for capture dates.
//!
//! A *wall* value is local clock time packed into an `i64`: seconds since
//! 1970-01-01T00:00:00 with no timezone attached. EXIF times are naive local
//! times and map to a wall value directly. Absolute times (file timestamps,
//! XMP/ISO strings with an offset, video `creation_time` tags) are converted
//! to the machine's local wall time with libc's `localtime_r`.

/// English month names, index 0 = January.
pub const MONTHS: [&str; 12] = [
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

const SECS_PER_DAY: i64 = 86_400;

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's algorithm).
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month as i64 + 9) % 12; // March = 0
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Inverse of [`days_from_civil`]: `(year, month, day)`.
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// Wall value for a naive date and time.
pub fn wall_from_parts(
    year: i64,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
) -> i64 {
    days_from_civil(year, month, day) * SECS_PER_DAY
        + i64::from(hour) * 3600
        + i64::from(minute) * 60
        + i64::from(second)
}

/// Year of a wall value.
pub fn year_of(wall: i64) -> i64 {
    civil_from_days(wall.div_euclid(SECS_PER_DAY)).0
}

/// `(year, month)` a wall value falls in. Used as the group key.
pub fn month_key(wall: i64) -> (i64, u32) {
    let (y, m, _) = civil_from_days(wall.div_euclid(SECS_PER_DAY));
    (y, m)
}

/// Group heading, for example `January 2026`.
pub fn month_label((year, month): (i64, u32)) -> String {
    format!("{} {}", MONTHS[(month - 1) as usize], year)
}

/// Converts Unix seconds (UTC) to local wall time using the system timezone.
pub fn utc_to_local_wall(utc: i64) -> i64 {
    let t = utc as libc::time_t;
    // SAFETY: `localtime_r` only writes into the `tm` we pass; both pointers are valid.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let converted = unsafe { !libc::localtime_r(&t, &mut tm).is_null() };
    if converted {
        utc + i64::from(tm.tm_gmtoff)
    } else {
        utc
    }
}

/// Inverse of [`utc_to_local_wall`]: Unix seconds (UTC) for a local wall time.
/// Uses the system timezone, including its DST rules for that date.
pub fn local_wall_to_utc(wall: i64) -> i64 {
    let (year, month, day) = civil_from_days(wall.div_euclid(SECS_PER_DAY));
    let seconds = wall.rem_euclid(SECS_PER_DAY);
    // SAFETY: `mktime` reads and updates only the `tm` we pass.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = (year - 1900) as libc::c_int;
    tm.tm_mon = (month - 1) as libc::c_int;
    tm.tm_mday = day as libc::c_int;
    tm.tm_hour = (seconds / 3600) as libc::c_int;
    tm.tm_min = ((seconds / 60) % 60) as libc::c_int;
    tm.tm_sec = (seconds % 60) as libc::c_int;
    tm.tm_isdst = -1;
    let utc = unsafe { libc::mktime(&mut tm) };
    if utc == -1 {
        wall
    } else {
        utc as i64
    }
}

/// A parsed date-time string.
#[derive(Debug, PartialEq, Eq)]
pub enum Stamp {
    /// Local wall-clock time with no zone (EXIF).
    Naive(i64),
    /// Absolute time, Unix seconds UTC (the string carried a zone).
    Absolute(i64),
}

/// Parses the date forms found in metadata:
/// - EXIF: `2026:01:02 10:20:30`
/// - ISO 8601 / XMP: `2026-01-02`, `2026-01-02T10:20:30`, with optional
///   fractional seconds and a `Z` or `±HH:MM` / `±HHMM` zone
/// - RFC 1123 (PNG `Creation Time`): `Fri, 02 Jan 2026 10:20:30 +0000`
pub fn parse_stamp(text: &str) -> Option<Stamp> {
    let text = text.trim();
    parse_iso(text).or_else(|| parse_rfc1123(text))
}

fn digits(b: &[u8], at: usize, n: usize) -> Option<i64> {
    let part = b.get(at..at + n)?;
    if !part.iter().all(u8::is_ascii_digit) {
        return None;
    }
    part.iter()
        .try_fold(0i64, |acc, &c| Some(acc * 10 + i64::from(c - b'0')))
}

fn valid_date(year: i64, month: u32, day: u32) -> bool {
    (1900..=2200).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day)
}

fn parse_iso(text: &str) -> Option<Stamp> {
    let b = text.as_bytes();
    let year = digits(b, 0, 4)?;
    let sep = *b.get(4)?;
    if sep != b'-' && sep != b':' {
        return None;
    }
    let month = digits(b, 5, 2)? as u32;
    if *b.get(7)? != sep {
        return None;
    }
    let day = digits(b, 8, 2)? as u32;
    if !valid_date(year, month, day) {
        return None;
    }
    let (mut hour, mut minute, mut second) = (0u32, 0u32, 0u32);
    let mut at = 10;
    if matches!(b.get(at), Some(b' ') | Some(b'T')) {
        hour = digits(b, at + 1, 2)? as u32;
        if *b.get(at + 3)? != b':' {
            return None;
        }
        minute = digits(b, at + 4, 2)? as u32;
        at += 6;
        if b.get(at) == Some(&b':') {
            second = digits(b, at + 1, 2)? as u32;
            at += 3;
        }
        if hour > 23 || minute > 59 || second > 60 {
            return None;
        }
        // Skip fractional seconds.
        if b.get(at) == Some(&b'.') {
            at += 1;
            while b.get(at).is_some_and(u8::is_ascii_digit) {
                at += 1;
            }
        }
    }
    let wall = wall_from_parts(year, month, day, hour, minute, second);
    let rest = &text[at.min(text.len())..];
    match rest {
        "" => Some(Stamp::Naive(wall)),
        "Z" | "z" => Some(Stamp::Absolute(wall)),
        _ => parse_offset(rest).map(|off| Stamp::Absolute(wall - off)),
    }
}

/// `+HH:MM`, `-HHMM`, `+HH` as seconds east of UTC.
fn parse_offset(rest: &str) -> Option<i64> {
    let b = rest.as_bytes();
    let sign = match *b.first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let hours = digits(b, 1, 2)?;
    let minutes = match b.len() {
        3 => 0,
        5 => digits(b, 3, 2)?,
        6 if b[3] == b':' => digits(b, 4, 2)?,
        _ => return None,
    };
    Some(sign * (hours * 3600 + minutes * 60))
}

fn parse_rfc1123(text: &str) -> Option<Stamp> {
    const NAMES: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let mut day = None;
    let mut month = None;
    let mut year = None;
    let mut time = None;
    let mut offset = None;
    for token in text.split(|c: char| c.is_whitespace() || c == ',') {
        if token.is_empty() {
            continue;
        }
        if token.contains(':') {
            let parts: Vec<&str> = token.split(':').collect();
            if parts.len() != 3 {
                return None;
            }
            let p: Vec<u32> = parts
                .iter()
                .map(|s| s.parse().ok())
                .collect::<Option<_>>()?;
            time = Some((p[0], p[1], p[2]));
        } else if token.starts_with(['+', '-']) {
            offset = Some(parse_offset(token)?);
        } else if token.eq_ignore_ascii_case("gmt") || token.eq_ignore_ascii_case("utc") {
            offset = Some(0);
        } else if let Some(m) = NAMES
            .iter()
            .position(|n| token.len() >= 3 && token[..3].eq_ignore_ascii_case(n))
        {
            month = Some(m as u32 + 1);
        } else if token.len() == 4 && token.bytes().all(|c| c.is_ascii_digit()) {
            year = token.parse::<i64>().ok();
        } else if token.bytes().all(|c| c.is_ascii_digit()) && token.len() <= 2 {
            day = token.parse::<u32>().ok();
        }
        // Weekday names and other tokens are ignored.
    }
    let (year, month, day) = (year?, month?, day?);
    let (h, m, s) = time?;
    if !valid_date(year, month, day) || h > 23 || m > 59 || s > 60 {
        return None;
    }
    let wall = wall_from_parts(year, month, day, h, m, s);
    Some(match offset {
        Some(off) => Stamp::Absolute(wall - off),
        None => Stamp::Naive(wall),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        for days in [-100_000i64, -1, 0, 1, 20_000, 20_817] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
        assert_eq!(
            civil_from_days(days_from_civil(2026, 12, 23)),
            (2026, 12, 23)
        );
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
    }

    #[test]
    fn month_label_format() {
        assert_eq!(month_label((2026, 1)), "January 2026");
        assert_eq!(month_label((2025, 12)), "December 2025");
    }

    #[test]
    fn exif_form_is_naive() {
        assert_eq!(
            parse_stamp("2026:01:02 10:20:30"),
            Some(Stamp::Naive(wall_from_parts(2026, 1, 2, 10, 20, 30)))
        );
    }

    #[test]
    fn iso_with_zone_is_absolute() {
        let utc = wall_from_parts(2026, 1, 2, 9, 20, 30);
        assert_eq!(
            parse_stamp("2026-01-02T10:20:30+01:00"),
            Some(Stamp::Absolute(utc))
        );
        assert_eq!(
            parse_stamp("2026-01-02T09:20:30.123Z"),
            Some(Stamp::Absolute(utc))
        );
        assert_eq!(
            parse_stamp("2026-01-02T10:20:30.000000Z"),
            Some(Stamp::Absolute(wall_from_parts(2026, 1, 2, 10, 20, 30)))
        );
    }

    #[test]
    fn date_only_is_midnight() {
        assert_eq!(
            parse_stamp("2019-07-04"),
            Some(Stamp::Naive(wall_from_parts(2019, 7, 4, 0, 0, 0)))
        );
    }

    #[test]
    fn rfc1123_png_creation_time() {
        assert_eq!(
            parse_stamp("Fri, 02 Jan 2026 10:20:30 +0000"),
            Some(Stamp::Absolute(wall_from_parts(2026, 1, 2, 10, 20, 30)))
        );
        assert_eq!(
            parse_stamp("2 Jan 2026 10:20:30 GMT"),
            Some(Stamp::Absolute(wall_from_parts(2026, 1, 2, 10, 20, 30)))
        );
    }

    #[test]
    fn rejects_garbage_and_zero_dates() {
        assert_eq!(parse_stamp("0000:00:00 00:00:00"), None);
        assert_eq!(parse_stamp("not a date"), None);
        assert_eq!(parse_stamp("2026:13:01 10:00:00"), None);
    }
}
