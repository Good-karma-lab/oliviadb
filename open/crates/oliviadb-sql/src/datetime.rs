// SPDX-License-Identifier: Apache-2.0
//! Dates and timestamps: reading the text of a literal or a parameter as a value of the
//! column's type, and writing values as PostgreSQL does (`TimeZone` is UTC).
//!
//! Input follows PostgreSQL 16 documentation, 8.5.1 "Date/Time Input" and 8.5.1.2 "Dates",
//! 8.5.1.3 "Times", 8.5.1.4 "Time Stamps" and 8.5.1.5 "Time Zones"
//! (https://www.postgresql.org/docs/16/datatype-datetime.html), in the ISO 8601 forms: a date
//! `YYYY-MM-DD`; a timestamp `YYYY-MM-DD[ T]HH:MM[:SS[.ffffff]]` with an optional zone (`Z`,
//! `UTC`, `+HH`, `+HH:MM`, `+HHMM`, `-05`), the time of a bare date being midnight; a zone in
//! the input of a `date` or a `timestamp without time zone` is read and ignored (a `date`
//! given with a time also keeps the day only). A timestamp without a zone is in the session's
//! time zone, UTC. Fractions of a second are rounded to microseconds. A text that is not of
//! these forms is SQLSTATE 22007 (invalid_datetime_format), a field out of range (month 13,
//! February 30) 22008 (datetime_field_overflow): Appendix A of the documentation. Other input
//! forms of PostgreSQL (`3/1/2026`, month names, ...) are refused with 22007 by name, never
//! guessed.

/// Days since 1970-01-01 and the microseconds into that day of a parsed text.
struct Parsed {
    days: i64,
    micros: i64,
    /// Seconds east of UTC of the zone in the text.
    zone: Option<i64>,
    time: bool,
}

const USEC_DAY: i64 = 86_400_000_000;

fn syntax(what: &str, t: &str) -> String {
    format!("22007:invalid input syntax for type {what}: \"{t}\"")
}

fn range(t: &str) -> String {
    format!("22008:date/time field value out of range: \"{t}\"")
}

fn leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn month_days(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if leap(y) {
                29
            } else {
                28
            }
        }
    }
}

fn digits(b: &[u8], i: &mut usize, min: usize, max: usize) -> Option<i64> {
    let st = *i;
    while *i < b.len() && *i - st < max && b[*i].is_ascii_digit() {
        *i += 1;
    }
    if *i - st < min {
        return None;
    }
    std::str::from_utf8(&b[st..*i]).ok()?.parse().ok()
}

fn parse(text: &str, what: &str) -> Result<Parsed, String> {
    let t = text.trim();
    let b = t.as_bytes();
    let bad = || syntax(what, text);
    let mut i = 0;
    let y = digits(b, &mut i, 1, 6).ok_or_else(bad)?;
    if b.get(i) != Some(&b'-') {
        return Err(bad());
    }
    i += 1;
    let m = digits(b, &mut i, 1, 2).ok_or_else(bad)?;
    if b.get(i) != Some(&b'-') {
        return Err(bad());
    }
    i += 1;
    let d = digits(b, &mut i, 1, 2).ok_or_else(bad)?;
    if !(1..=12).contains(&m) || y < 1 || d < 1 || d > month_days(y, m as u32) as i64 {
        return Err(range(text));
    }
    let days = crate::exec::days(y, m as u32, d as u32);
    let mut micros = 0;
    let mut time = false;
    // A separator (T or blanks) before a time or a zone.
    let mut j = i;
    if b.get(j) == Some(&b'T') || b.get(j) == Some(&b't') {
        j += 1;
    } else {
        while b.get(j) == Some(&b' ') {
            j += 1;
        }
    }
    if j > i && b.get(j).is_some_and(u8::is_ascii_digit) {
        // hh:mm[:ss[.f]]
        let h = digits(b, &mut j, 1, 2).ok_or_else(bad)?;
        if b.get(j) != Some(&b':') {
            return Err(bad());
        }
        j += 1;
        let mi = digits(b, &mut j, 1, 2).ok_or_else(bad)?;
        let mut s = 0;
        let mut frac = 0i64;
        if b.get(j) == Some(&b':') {
            j += 1;
            s = digits(b, &mut j, 1, 2).ok_or_else(bad)?;
            if b.get(j) == Some(&b'.') {
                j += 1;
                let st = j;
                while b.get(j).is_some_and(u8::is_ascii_digit) {
                    j += 1;
                }
                if j == st {
                    return Err(bad());
                }
                let f = &t[st..j];
                let mut v: i64 = f.chars().take(6).collect::<String>().parse().map_err(|_| bad())?;
                v *= 10i64.pow(6 - f.len().min(6) as u32);
                if f.len() > 6 && f.as_bytes()[6] >= b'5' {
                    v += 1;
                }
                frac = v;
            }
        }
        let t24 = h == 24 && mi == 0 && s == 0 && frac == 0;
        if !(0..=23).contains(&h) && !t24 || !(0..=59).contains(&mi) || !(0..=59).contains(&s) {
            return Err(range(text));
        }
        micros = ((h * 60 + mi) * 60 + s) * 1_000_000 + frac;
        time = true;
        i = j;
    } else {
        i = j.max(i);
    }
    while b.get(i) == Some(&b' ') {
        i += 1;
    }
    let mut zone = None;
    if i < b.len() {
        let rest = &t[i..];
        if rest.eq_ignore_ascii_case("z") || rest.eq_ignore_ascii_case("utc") || rest.eq_ignore_ascii_case("gmt") {
            zone = Some(0);
        } else if rest.starts_with(['+', '-']) {
            let sign = if rest.starts_with('-') { -1 } else { 1 };
            let r = &rest.as_bytes()[1..];
            let mut k = 0;
            let hh = digits(r, &mut k, 1, 2).ok_or_else(bad)?;
            let (mut mm, mut ss) = (0, 0);
            if r.get(k) == Some(&b':') {
                k += 1;
                mm = digits(r, &mut k, 2, 2).ok_or_else(bad)?;
                if r.get(k) == Some(&b':') {
                    k += 1;
                    ss = digits(r, &mut k, 2, 2).ok_or_else(bad)?;
                }
            } else if k == 2 && r.len() >= 4 {
                mm = digits(r, &mut k, 2, 2).ok_or_else(bad)?;
            }
            if k != r.len() {
                return Err(bad());
            }
            if hh > 15 || mm > 59 || ss > 59 {
                return Err(range(text));
            }
            zone = Some(sign * (hh * 3600 + mm * 60 + ss));
        } else {
            return Err(bad());
        }
    }
    Ok(Parsed { days, micros, zone, time })
}

/// The day (days since 1970-01-01) of the text of a `date`.
pub fn parse_date(text: &str) -> Result<i64, String> {
    let p = parse(text, "date")?;
    Ok(p.days + p.micros / USEC_DAY)
}

/// Microseconds since 1970-01-01 00:00:00 of a `timestamp without time zone`.
pub fn parse_timestamp(text: &str) -> Result<i64, String> {
    let p = parse(text, "timestamp")?;
    Ok(p.days * USEC_DAY + p.micros)
}

/// Microseconds since 1970-01-01 00:00:00 UTC of a `timestamp with time zone`: the zone of the
/// text, else UTC.
pub fn parse_timestamptz(text: &str) -> Result<i64, String> {
    let p = parse(text, "timestamp with time zone")?;
    let _ = p.time;
    Ok(p.days * USEC_DAY + p.micros - p.zone.unwrap_or(0) * 1_000_000)
}

pub fn fmt_date(days: i64) -> String {
    let (y, m, d) = crate::exec::civil(days);
    format!("{y:04}-{m:02}-{d:02}")
}

fn time_text(micros_of_day: i64) -> String {
    let s = micros_of_day / 1_000_000;
    let f = micros_of_day % 1_000_000;
    let base = format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
    if f == 0 { base } else { format!("{base}.{}", format!("{f:06}").trim_end_matches('0')) }
}

/// `2026-03-01 10:00:00.5` (a `timestamp`).
pub fn fmt_timestamp(micros: i64) -> String {
    format!("{} {}", fmt_date(micros.div_euclid(USEC_DAY)), time_text(micros.rem_euclid(USEC_DAY)))
}

/// `2026-03-01 10:00:00.5+00` (a `timestamp with time zone` shown in UTC; trailing zeros of the
/// fraction dropped, as PostgreSQL 16 writes it).
pub fn fmt_timestamptz(micros: i64) -> String {
    format!("{}+00", fmt_timestamp(micros))
}

/// `date_trunc(field, ts)` (PostgreSQL 16 documentation, 9.9.2 "date_trunc",
/// https://www.postgresql.org/docs/16/functions-datetime.html#FUNCTIONS-DATETIME-TRUNC) on
/// microseconds since 1970 in UTC.
pub fn trunc(field: &str, micros: i64) -> Result<i64, String> {
    let days = micros.div_euclid(USEC_DAY);
    let (y, m, _) = crate::exec::civil(days);
    let day_start = days * USEC_DAY;
    Ok(match field {
        "microseconds" | "microsecond" => micros,
        "milliseconds" | "millisecond" => micros - micros.rem_euclid(1000),
        "second" | "seconds" => micros - micros.rem_euclid(1_000_000),
        "minute" | "minutes" => micros - micros.rem_euclid(60_000_000),
        "hour" | "hours" => micros - micros.rem_euclid(3_600_000_000),
        "day" | "days" => day_start,
        // Monday of the week (ISO weeks).
        "week" | "weeks" => (days - (days + 3).rem_euclid(7)) * USEC_DAY,
        "month" | "months" => crate::exec::days(y, m, 1) * USEC_DAY,
        "quarter" | "quarters" => crate::exec::days(y, (m - 1) / 3 * 3 + 1, 1) * USEC_DAY,
        "year" | "years" => crate::exec::days(y, 1, 1) * USEC_DAY,
        "decade" | "decades" => crate::exec::days(y.div_euclid(10) * 10, 1, 1) * USEC_DAY,
        "century" | "centuries" => crate::exec::days((y - 1).div_euclid(100) * 100 + 1, 1, 1) * USEC_DAY,
        "millennium" | "millennia" => crate::exec::days((y - 1).div_euclid(1000) * 1000 + 1, 1, 1) * USEC_DAY,
        f => return Err(format!("22023:unit \"{f}\" not recognized for type timestamp with time zone")),
    })
}

/// `extract(field FROM ts)` (PostgreSQL 16 documentation, 9.9.1 "EXTRACT, date_part",
/// https://www.postgresql.org/docs/16/functions-datetime.html#FUNCTIONS-DATETIME-EXTRACT): the
/// field as (digits, scale) of a numeric, from microseconds since 1970 in UTC.
pub fn extract(field: &str, micros: i64) -> Result<(i128, u32), String> {
    let days = micros.div_euclid(USEC_DAY);
    let tod = micros.rem_euclid(USEC_DAY);
    let (y, m, d) = crate::exec::civil(days);
    let whole = |v: i64| Ok((v as i128, 0));
    match field {
        "year" => whole(y),
        "month" => whole(m as i64),
        "day" => whole(d as i64),
        "hour" => whole(tod / 3_600_000_000),
        "minute" => whole(tod / 60_000_000 % 60),
        // Seconds with their fraction, six digits.
        "second" => Ok(((tod % 60_000_000) as i128, 6)),
        "milliseconds" => Ok(((tod % 60_000_000) as i128, 3)),
        "microseconds" => whole(tod % 60_000_000),
        "quarter" => whole(((m - 1) / 3 + 1) as i64),
        "decade" => whole(y.div_euclid(10)),
        "century" => whole(if y > 0 { (y + 99) / 100 } else { -((-y) / 100 + 1) }),
        "millennium" => whole(if y > 0 { (y + 999) / 1000 } else { -((-y) / 1000 + 1) }),
        // 0 (Sunday) to 6.
        "dow" => whole((days + 4).rem_euclid(7)),
        // 1 (Monday) to 7.
        "isodow" => whole((days + 3).rem_euclid(7) + 1),
        "doy" => whole(days - crate::exec::days(y, 1, 1) + 1),
        "epoch" => Ok((micros as i128, 6)),
        "week" => {
            // ISO 8601 week: the week with the year's first Thursday is week 1.
            let thursday = days - (days + 3).rem_euclid(7) + 3;
            let (ty, _, _) = crate::exec::civil(thursday);
            whole((thursday - crate::exec::days(ty, 1, 1)) / 7 + 1)
        }
        f => Err(format!("22023:unit \"{f}\" not recognized for type timestamp with time zone")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Forms and values of PostgreSQL 16 documentation 8.5.1 (Table 8.10 "Date Input", Table
    /// 8.11 "Time Input", Table 8.12 "Time Zone Input"): ISO 8601 `T` separator, `Z`, offsets.
    #[test]
    fn iso_input_forms() {
        let utc = |t: &str| fmt_timestamptz(parse_timestamptz(t).unwrap());
        assert_eq!(utc("2026-03-01T10:00:00Z"), "2026-03-01 10:00:00+00");
        assert_eq!(utc("2026-03-01 06:00:00-05"), "2026-03-01 11:00:00+00");
        assert_eq!(utc("2026-03-01 11:00:00.50+01:00"), "2026-03-01 10:00:00.5+00");
        assert_eq!(utc("2026-03-01 11:00:00 +0100"), "2026-03-01 10:00:00+00");
        assert_eq!(utc("2026-03-01"), "2026-03-01 00:00:00+00");
        assert_eq!(utc("2026-03-02 11:30:00.500+00"), "2026-03-02 11:30:00.5+00");
        assert_eq!(utc("2026-03-01 10:00:00.1234565"), "2026-03-01 10:00:00.123457+00");
        // A date ignores a zone and a time.
        assert_eq!(fmt_date(parse_date("2000-02-29 +01").unwrap()), "2000-02-29");
        assert_eq!(fmt_date(parse_date("2000-02-29 23:59:59").unwrap()), "2000-02-29");
        assert_eq!(fmt_timestamp(parse_timestamp("2026-03-01 10:00:00+05").unwrap()), "2026-03-01 10:00:00");
    }

    #[test]
    fn errors_are_22007_and_22008() {
        assert!(parse_date("not a date").unwrap_err().starts_with("22007:"));
        assert!(parse_date("2026-13-01").unwrap_err().starts_with("22008:"));
        assert!(parse_date("2026-02-29").unwrap_err().starts_with("22008:"));
        assert!(parse_timestamptz("2026-03-01 25:00:00").unwrap_err().starts_with("22008:"));
        assert!(parse_timestamptz("2026-03-01 10:00:00 Mars").unwrap_err().starts_with("22007:"));
    }

    #[test]
    fn truncation_and_fields() {
        let t = parse_timestamptz("2026-03-04 15:16:17.25").unwrap();
        assert_eq!(fmt_timestamptz(trunc("month", t).unwrap()), "2026-03-01 00:00:00+00");
        assert_eq!(fmt_timestamptz(trunc("year", t).unwrap()), "2026-01-01 00:00:00+00");
        assert_eq!(fmt_timestamptz(trunc("quarter", t).unwrap()), "2026-01-01 00:00:00+00");
        // 2026-03-04 is a Wednesday; its week starts Monday 2026-03-02.
        assert_eq!(fmt_timestamptz(trunc("week", t).unwrap()), "2026-03-02 00:00:00+00");
        assert_eq!(fmt_timestamptz(trunc("hour", t).unwrap()), "2026-03-04 15:00:00+00");
        assert_eq!(extract("dow", t).unwrap(), (3, 0));
        assert_eq!(extract("doy", t).unwrap(), (63, 0));
        assert_eq!(extract("second", t).unwrap(), (17_250_000, 6));
        assert_eq!(extract("week", t).unwrap(), (10, 0));
        // 2021-01-03 (a Sunday) belongs to ISO week 53 of 2020.
        assert_eq!(extract("week", parse_timestamptz("2021-01-03").unwrap()).unwrap(), (53, 0));
    }
}
