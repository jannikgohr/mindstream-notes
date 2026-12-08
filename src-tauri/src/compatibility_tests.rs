//! The markers that decide whether an older app can still use this app's data
//! and server, pinned in compatibility.json next to `last_breaking`.

const COMPATIBILITY: &str = include_str!("../../compatibility.json");

fn pinned(marker: &str) -> i64 {
    let file: serde_json::Value = serde_json::from_str(COMPATIBILITY).expect("compatibility.json");
    file["markers"][marker]
        .as_i64()
        .unwrap_or_else(|| panic!("compatibility.json has no number markers.{marker}"))
}

fn assert_pinned(marker: &str, actual: i64, meaning: &str) {
    assert_eq!(
        actual,
        pinned(marker),
        "\n\n{marker} changed to {actual}, and compatibility.json still pins {}. {meaning} \
         That is a breaking release: in compatibility.json set last_breaking to the version \
         this change ships in, point upgrade_notes at the notes for it, and set \
         markers.{marker} to {actual}. See docs/internal/releasing.md.\n",
        pinned(marker),
    );
}

#[test]
fn the_protocol_level_is_pinned() {
    assert_pinned(
        "protocol_level",
        mindstream_sync_core::server::SUPPORTED_PROTOCOL.into(),
        "Apps before this change cannot sync with a server at the new level.",
    );
}

#[test]
fn the_database_lineage_is_pinned() {
    assert_pinned(
        "database_application_id",
        mindstream_storage_core::migrations::APPLICATION_ID.into(),
        "Apps before this change refuse a database with the new application_id, and this \
         app refuses theirs.",
    );
}
