//! Times are integer milliseconds since the Unix epoch in SQLite and
//! RFC 3339 strings everywhere a time leaves Rust.
use chrono::{DateTime, SecondsFormat, Utc};

pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

pub fn to_rfc3339(ms: i64) -> String {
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
}
