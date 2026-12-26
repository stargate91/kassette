/// Formats milliseconds as `[HH:]MM:SS` into `out`.
pub fn format_duration_ms_into(ms: u64, out: &mut String) {
    use std::fmt::Write;
    let total_secs = ms / 1000;
    let secs = total_secs % 60;
    let mins = (total_secs / 60) % 60;
    let hours = total_secs / 3600;
    if hours > 0 {
        let _ = write!(out, "{hours}:{mins:02}:{secs:02}");
    } else {
        let _ = write!(out, "{mins}:{secs:02}");
    }
}

/// Formats milliseconds as `[HH:]MM:SS`.
pub fn format_duration_ms(ms: u64) -> String {
    let mut out = String::with_capacity(8);
    format_duration_ms_into(ms, &mut out);
    out
}

/// Formats an integer with ASCII space thousands separators (e.g. `12 345 678`).
pub fn format_thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, ch) in s.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(' ');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

/// Converts days since Unix epoch (`1970-01-01`) to `(year, month, day)` in UTC
/// using Howard Hinnant's civil-from-days algorithm.
pub fn utc_civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

/// Computes Unix timestamp of Jan 1 00:00:00 UTC for the year containing `unix_secs`.
pub fn utc_year_start_unix(unix_secs: i64) -> i64 {
    let (year, _, _) = utc_civil_from_days(unix_secs.div_euclid(86_400));
    let y_adj = year - 1;
    let era = y_adj.div_euclid(400);
    let yoe = (y_adj - era * 400) as u64;
    let doy = 306_u64; // March 1..Jan 1 offset when m = 1 -> (153*10+2)/5 = 306
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days_jan1 = era * 146_097 + doe as i64 - 719_468;
    days_jan1 * 86_400
}

/// Formats a Unix timestamp (seconds) as `YYYY-MM-DD HH:MM:SS UTC`.
pub fn format_utc_datetime(unix_secs: i64) -> String {
    let secs = unix_secs.max(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;
    let (year, month, day) = utc_civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02} {hh:02}:{mm:02}:{ss:02} UTC")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_calendar_and_number_formatting_helpers() {
        assert_eq!(format_thousands(0), "0");
        assert_eq!(format_thousands(1_234_567), "1 234 567");
        assert_eq!(utc_year_start_unix(1_718_409_600), 1_704_067_200);
        assert_eq!(utc_year_start_unix(1_735_689_600), 1_735_689_600);
        assert_eq!(utc_year_start_unix(1_735_689_599), 1_704_067_200);
        assert_eq!(format_utc_datetime(1_704_067_200), "2024-01-01 00:00:00 UTC");
    }
}

