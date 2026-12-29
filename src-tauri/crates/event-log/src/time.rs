//! Calendar arithmetic on epoch milliseconds (UTC), with no dependency: ISO 8601 timestamps and ISO week names.

const DAY_MS: i64 = 86_400_000;

/// (year, month 1-12, day 1-31) of a day count since 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Days since 1970-01-01 of a civil date (the inverse, `days_from_civil`).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `2026-11-03T02:10:00.000Z`, as `Date.prototype.toISOString` writes it (years 0 to 9999).
pub fn iso8601(ms: u64) -> String {
    let ms = ms as i64;
    let days = ms.div_euclid(DAY_MS);
    let rem = ms.rem_euclid(DAY_MS);
    let (y, mo, d) = civil_from_days(days);
    let (h, mi, s, milli) = (
        rem / 3_600_000,
        rem / 60_000 % 60,
        rem / 1000 % 60,
        rem % 1000,
    );
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{milli:03}Z")
}

/// The ISO week (`2026-W45`) that contains this instant, in UTC: weeks start on Monday, and week 1 holds the year's
/// first Thursday. This names the weekly file (design 5.2).
pub fn iso_week(ms: u64) -> String {
    let days = (ms as i64).div_euclid(DAY_MS);
    let weekday = (days + 3).rem_euclid(7); // 0 = Monday; 1970-01-01 was a Thursday
    let thursday = days - weekday + 3; // the Thursday of this ISO week decides its year
    let (year, _, _) = civil_from_days(thursday);
    let week1_thursday = {
        let jan4 = days_from_civil(year, 1, 4);
        jan4 - (jan4 + 3).rem_euclid(7) + 3
    };
    let week = (thursday - week1_thursday) / 7 + 1;
    format!("{year:04}-W{week:02}")
}

/// True for a well-formed week name, `^\d{4}-W\d{2}$` with week 01 to 53.
pub fn valid_week(w: &str) -> bool {
    let b = w.as_bytes();
    b.len() == 8
        && b[..4].iter().all(u8::is_ascii_digit)
        && &b[4..6] == b"-W"
        && b[6..].iter().all(u8::is_ascii_digit)
        && matches!(w[6..].parse::<u32>(), Ok(1..=53))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso8601_matches_to_iso_string() {
        assert_eq!(iso8601(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso8601(1_793_664_000_000), "2026-11-03T00:00:00.000Z");
        assert_eq!(
            iso8601(1_793_664_000_000 + 7_800_123),
            "2026-11-03T02:10:00.123Z"
        );
        assert_eq!(iso8601(951_782_400_000), "2000-02-29T00:00:00.000Z");
    }

    #[test]
    fn iso_weeks_at_the_year_edges() {
        let at = |y, m, d| days_from_civil(y, m, d) as u64 * DAY_MS as u64;
        assert_eq!(iso_week(at(2026, 11, 3)), "2026-W45");
        assert_eq!(iso_week(at(2026, 11, 2)), "2026-W45"); // Monday
        assert_eq!(iso_week(at(2026, 11, 1)), "2026-W44"); // Sunday
        assert_eq!(iso_week(at(2021, 1, 3)), "2020-W53"); // a 53-week year spills into January
        assert_eq!(iso_week(at(2024, 12, 30)), "2025-W01"); // December into week 1 of the next year
        assert_eq!(iso_week(at(2026, 1, 1)), "2026-W01");
    }

    #[test]
    fn week_names() {
        assert!(valid_week("2026-W45"));
        assert!(!valid_week("2026-W00") && !valid_week("2026-W54"));
        for bad in [
            "2026-W5",
            "2026W45",
            "../etc/x",
            "2026-w45",
            "2026-W45.jsonl",
            "2026-W54",
            "2026-W00",
        ] {
            assert!(!valid_week(bad), "{bad}");
        }
    }
}
