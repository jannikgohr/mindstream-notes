//! `host_cases.json`, which the browser host (`browser-host.test.ts`) and the
//! SDK's mock host (`mock-host.test.ts`) run too: what the three hosts have to
//! answer alike.

use mindstream_plugin_runtime::host::{
    CallSetup, HostContext, IndexedNoteData, NoteData, NoteDataSubject, NoteMeta, NoteQuery,
    QueuedJob,
};
use mindstream_plugin_runtime::{limits, HostError};
use serde::Deserialize;

const CASES: &str = include_str!("host_cases.json");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cases {
    #[cfg_attr(not(unix), allow(dead_code))]
    clock_add: Vec<ClockAdd>,
    days: Vec<Day>,
    newest_first: Vec<Edited>,
    find: Find,
    json: Vec<Json>,
}

#[derive(Deserialize)]
#[cfg_attr(not(unix), allow(dead_code))]
struct ClockAdd {
    at: String,
    amount: i64,
    unit: String,
    expect: Option<String>,
}

#[derive(Deserialize)]
struct Day {
    day: String,
    valid: bool,
}

#[derive(Deserialize)]
struct Edited {
    id: String,
    modified: String,
}

#[derive(Deserialize)]
struct Find {
    index: Vec<Entry>,
    cases: Vec<Range>,
}

#[derive(Deserialize)]
struct Entry {
    note: String,
    value: String,
}

#[derive(Deserialize)]
struct Range {
    first: String,
    last: String,
    expect: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct Json {
    text: String,
    valid: bool,
}

fn cases() -> Cases {
    serde_json::from_str(CASES).unwrap()
}

fn host(setup: CallSetup) -> HostContext {
    HostContext::new(
        CallSetup {
            permissions: ["notes.read", "noteData.read", "noteData.write"]
                .map(String::from)
                .to_vec(),
            ..setup
        },
        limits::WASM.resolve(None, None),
        limits::NATIVE_ALLOWANCE,
    )
}

/// `None` for a refusal of what the plugin passed.
fn answer<T>(result: Result<T, HostError>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(HostError::Invalid(_)) => None,
        Err(other) => panic!("{other}"),
    }
}

/// Windows reads its zone from the system, not `TZ`.
#[cfg(unix)]
#[test]
fn clock_add() {
    use mindstream_plugin_runtime::dates::{DateInput, TimeUnit};
    // Europe/Berlin's rules, which need no time zone database.
    std::env::set_var("TZ", "CET-1CEST,M3.5.0,M10.5.0/3");
    let host = host(CallSetup::default());
    for case in cases().clock_add {
        let unit = TimeUnit::parse(&case.unit).unwrap();
        assert_eq!(
            answer(host.date_add(&DateInput::Rfc3339(case.at.clone()), case.amount, unit)),
            case.expect,
            "{} + {} {}",
            case.at,
            case.amount,
            case.unit
        );
    }
}

#[test]
fn query_days() {
    let host = host(CallSetup::default());
    for case in cases().days {
        let query = NoteQuery {
            days: Some((&case.day, &case.day)),
            ..NoteQuery::default()
        };
        assert_eq!(
            answer(host.notes_query(&query)).is_some(),
            case.valid,
            "{}",
            case.day
        );
    }
}

#[test]
fn query_order() {
    let expect = cases().newest_first;
    let notes: Vec<_> = expect
        .iter()
        .rev()
        .map(|note| NoteMeta {
            id: note.id.clone(),
            title: note.id.clone(),
            tags: Vec::new(),
            kind: "markdown".into(),
            folder_id: None,
            folder_path: String::new(),
            created: note.modified.clone(),
            modified: note.modified.clone(),
        })
        .collect();
    let host = host(CallSetup {
        notes: notes.into(),
        ..CallSetup::default()
    });
    let found = host.notes_query(&NoteQuery::default()).unwrap();
    assert!(found
        .iter()
        .map(|dated| &dated.note.id)
        .eq(expect.iter().map(|note| &note.id)));
}

#[test]
fn note_data_find() {
    let find = cases().find;
    let host = host(CallSetup {
        note_index: find
            .index
            .into_iter()
            .map(|entry| IndexedNoteData {
                note_id: entry.note,
                key: "k".into(),
                json: entry.value,
            })
            .collect(),
        ..CallSetup::default()
    });
    for case in find.cases {
        let found = answer(host.note_data_find("k", &case.first, &case.last));
        let ids = found.map(|found| found.into_iter().map(|(note, _)| note).collect());
        assert_eq!(ids, case.expect, "{}..{}", case.first, case.last);
    }
}

#[test]
fn json_from_a_plugin() {
    let host = host(CallSetup {
        note_data: Some(NoteDataSubject {
            note_id: "n".into(),
            note: Some(NoteData {
                editable: true,
                ..NoteData::default()
            }),
        }),
        ..CallSetup::default()
    });
    for case in cases().json {
        let set = host.note_data_set("n", "k", Some(&case.text));
        assert_eq!(answer(set).is_some(), case.valid, "{}", case.text);
        let queued = host.jobs_queue(QueuedJob {
            dedupe_key: "k".into(),
            payload: case.text.clone(),
            prepare: "prepare".into(),
            continuation: "finish".into(),
            note_id: None,
            page_id: None,
        });
        assert_eq!(answer(queued).is_some(), case.valid, "{}", case.text);
    }
}
