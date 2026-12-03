//! The server's protocol level is pinned in compatibility.json next to
//! `last_breaking`, like the app's, see src-tauri/src/compatibility_tests.rs.

#[test]
fn the_protocol_level_is_pinned() {
    let file: serde_json::Value = serde_json::from_str(include_str!("../../../compatibility.json"))
        .expect("compatibility.json");
    let pinned = file["markers"]["protocol_level"].as_i64();
    let actual = i64::from(mindstream_server::PROTOCOL_LEVEL);
    assert_eq!(
        Some(actual),
        pinned,
        "\n\nPROTOCOL_LEVEL changed to {actual}, and compatibility.json pins {pinned:?}. Apps \
         before this change cannot sync with a server at the new level. That is a breaking \
         release: in compatibility.json set last_breaking to the version this change ships in, \
         point upgrade_notes at the notes for it, and set markers.protocol_level to {actual}. \
         See docs/internal/releasing.md.\n",
    );
}
