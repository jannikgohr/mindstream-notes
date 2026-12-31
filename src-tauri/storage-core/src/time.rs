//! Times are integer milliseconds since the Unix epoch in SQLite and
//! RFC 3339 strings everywhere a time leaves Rust.
use chrono::{DateTime, SecondsFormat, Utc};

pub fn now_ms() -> i64 {
    let now = Utc::now().timestamp_millis();
    #[cfg(any(test, feature = "test-support"))]
    let now = now + CLOCK_OFF_MS.get();
    now
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// How far this thread's clock is ahead, for tests of a wrong one.
    pub static CLOCK_OFF_MS: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

/// Fast stack-allocated RFC 3339 millisecond UTC formatter for common 4-digit
/// years `[0000-01-01, 9999-12-31]`. Returns `None` outside that range so the
/// caller can fall back to `chrono`.
pub fn format_rfc3339_buf(ms: i64) -> Option<[u8; 24]> {
    const MIN_MS: i64 = -62_167_219_200_000; // 0000-01-01T00:00:00.000Z
    const MAX_MS: i64 = 253_402_300_799_999; // 9999-12-31T23:59:59.999Z
    if !(MIN_MS..=MAX_MS).contains(&ms) {
        return None;
    }
    let secs = ms.div_euclid(1_000);
    let millis = ms.rem_euclid(1_000) as u32;
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400) as u32;
    let hour = sod / 3_600;
    let rem = sod % 3_600;
    let minute = rem / 60;
    let second = rem % 60;

    // Howard Hinnant's civil-from-days algorithm (proleptic Gregorian).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }
    let y = year as u32;
    Some([
        b'0' + (y / 1000) as u8,
        b'0' + ((y / 100) % 10) as u8,
        b'0' + ((y / 10) % 10) as u8,
        b'0' + (y % 10) as u8,
        b'-',
        b'0' + (month / 10) as u8,
        b'0' + (month % 10) as u8,
        b'-',
        b'0' + (day / 10) as u8,
        b'0' + (day % 10) as u8,
        b'T',
        b'0' + (hour / 10) as u8,
        b'0' + (hour % 10) as u8,
        b':',
        b'0' + (minute / 10) as u8,
        b'0' + (minute % 10) as u8,
        b':',
        b'0' + (second / 10) as u8,
        b'0' + (second % 10) as u8,
        b'.',
        b'0' + (millis / 100) as u8,
        b'0' + ((millis / 10) % 10) as u8,
        b'0' + (millis % 10) as u8,
        b'Z',
    ])
}

pub fn to_rfc3339(ms: i64) -> String {
    if let Some(buf) = format_rfc3339_buf(ms) {
        return String::from_utf8(buf.to_vec()).expect("ASCII RFC 3339 timestamp");
    }
    DateTime::<Utc>::from_timestamp_millis(ms)
        .unwrap_or_default()
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn from_rfc3339(value: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| time.timestamp_millis())
}

/// A time column as the string the frontend and the sync payloads carry.
pub fn column(row: &rusqlite::Row<'_>, name: &str) -> rusqlite::Result<String> {
    row.get::<_, i64>(name).map(to_rfc3339)
}

pub fn optional_column(row: &rusqlite::Row<'_>, name: &str) -> rusqlite::Result<Option<String>> {
    Ok(row.get::<_, Option<i64>>(name)?.map(to_rfc3339))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_survives_the_round_trip_through_its_string() {
        let ms = 1_796_126_400_123;
        assert_eq!(to_rfc3339(ms), "2026-12-01T12:00:00.123Z");
        assert_eq!(from_rfc3339(&to_rfc3339(ms)), Some(ms));
        assert_eq!(
            from_rfc3339("2026-12-01T13:00:00.123456789+01:00"),
            Some(ms)
        );
        assert_eq!(from_rfc3339("yesterday"), None);
    }

    #[test]
    fn fast_rfc3339_matches_chrono_across_boundaries() {
        let cases = [
            -62_167_219_200_000, // 0000-01-01T00:00:00.000Z
            -62_167_219_200_001, // before year 0000 (fallback)
            -1,                  // 1969-12-31T23:59:59.999Z
            0,                   // 1970-01-01T00:00:00.000Z
            951_782_400_000,     // 2000-02-29T00:00:00.000Z (century leap day)
            1_709_164_799_999,   // 2024-02-28T23:59:59.999Z
            1_709_164_800_000,   // 2024-02-29T00:00:00.000Z (leap day)
            1_709_251_200_000,   // 2024-03-01T00:00:00.000Z
            4_107_542_400_000,   // 2100-03-01T00:00:00.000Z (non-leap century)
            253_402_300_799_999, // 9999-12-31T23:59:59.999Z
            253_402_300_800_000, // year 10000 (fallback)
        ];
        for ms in cases {
            let expected = DateTime::<Utc>::from_timestamp_millis(ms)
                .unwrap_or_default()
                .to_rfc3339_opts(SecondsFormat::Millis, true);
            assert_eq!(to_rfc3339(ms), expected, "mismatch for ms={ms}");
        }
    }
}
