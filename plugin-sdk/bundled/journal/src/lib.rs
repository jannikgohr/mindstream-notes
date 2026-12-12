//! Shipped Journal plugin: daily notes and a calendar of the notes on each day.
//!
//! A daily note is the note Journal marked with its day (`day` in its note
//! data) when it created it, wherever it is now, and shows only on its own
//! day. Of two notes marked with one day, the one created first counts.
//! Other notes show on the day they were created and the day they were last
//! edited. Days are local `YYYY-MM-DD` strings; the host clock turns them into
//! paths, and the host's note queries bucket and count notes by their local
//! day, so a render costs the same however many notes share a day.
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

mod view;

wit_bindgen::generate!({ path: "../../wit", world: "mindstream:plugin/plugin" });
use mindstream::plugin::clock::{self, TimeUnit};
use mindstream::plugin::types::NoteMeta;
use mindstream::plugin::{note_data, notes};

const DEFAULT_PATH_FORMAT: &str = "YYYY-MM-DD";
/// The note data key that marks a daily note with its day.
const DAY_KEY: &str = "day";
const MAX_DAYS: u64 = 62;
/// Notes listed for the selected day, besides its daily note.
const MAX_LISTED: usize = 100;

fn host<T>(result: Result<T, mindstream::plugin::types::Error>) -> Result<T, String> {
    use mindstream::plugin::types::Error;
    result.map_err(|e| match e {
        Error::Denied(permission) => format!("permission {permission} was not granted"),
        Error::Invalid(message) | Error::Unavailable(message) | Error::Failed(message) => message,
    })
}

/// `YYYY-MM-DD`, checked by shape; the host clock rejects impossible dates.
fn day(value: &Value, field: &str) -> Result<String, String> {
    let s = value.as_str().unwrap_or_default();
    let b = s.as_bytes();
    let ok = b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit());
    if ok {
        Ok(s.to_string())
    } else {
        Err(format!("{field} must be a YYYY-MM-DD date"))
    }
}

/// A path format split into its parts on each `/` outside a `[...]`
/// literal, so `[/]` keeps a slash in a name.
fn path_parts(format: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut literal = false;
    for c in format.chars() {
        match c {
            '[' => literal = true,
            ']' => literal = false,
            '/' if !literal => {
                parts.push(String::new());
                continue;
            }
            _ => {}
        }
        parts.last_mut().unwrap().push(c);
    }
    parts
}

/// The UTC offset at the end of an RFC 3339 timestamp, or `Z`.
fn offset(timestamp: &str) -> &str {
    let tail = timestamp.len().saturating_sub(6);
    match timestamp.get(tail..) {
        Some(o) if o.starts_with(['+', '-']) && o.as_bytes()[3] == b':' => o,
        _ => "Z",
    }
}

struct Journal<'a> {
    input: &'a Value,
    /// Noon keeps a day's timestamp inside that day through any DST shift.
    noon_offset: String,
}

impl<'a> Journal<'a> {
    fn new(input: &'a Value) -> Self {
        let now = clock::now();
        Journal {
            input,
            noon_offset: offset(&now).to_string(),
        }
    }

    fn setting(&self, id: &str) -> Option<&str> {
        self.input["settings"][id]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    fn folder(&self) -> Option<&str> {
        self.setting("folder")
    }

    fn noon(&self, day: &str) -> String {
        format!("{day}T12:00:00{}", self.noon_offset)
    }

    /// The folders under the daily notes folder and the title of the daily
    /// note at `timestamp`, from the path format. Empty parts are skipped.
    fn path(&self, timestamp: &str) -> Result<(Vec<String>, String), String> {
        let format = self.setting("title-format").unwrap_or(DEFAULT_PATH_FORMAT);
        let mut names = Vec::new();
        for part in path_parts(format) {
            let name = host(clock::format(
                timestamp,
                &part,
                self.input["locale"].as_str(),
            ))?;
            let name = name.trim();
            if !name.is_empty() {
                names.push(name.to_string());
            }
        }
        let title = match names.pop() {
            Some(title) => title,
            None => host(clock::format(timestamp, DEFAULT_PATH_FORMAT, None))?,
        };
        Ok((names, title))
    }

    fn today(&self) -> Result<String, String> {
        host(clock::format(&clock::now(), "YYYY-MM-DD", None))
    }

    fn open_day(&self, day: &str) -> Result<Value, String> {
        let (folders, title) = self.path(&self.noon(day))?;
        let mut effect = json!({
            "effect": "openOrCreateNote",
            "title": title,
            "parentId": self.folder(),
            "data": { DAY_KEY: day },
            "match": DAY_KEY,
        });
        if !folders.is_empty() {
            effect["folders"] = json!(folders);
        }
        if let Some(template) = self.setting("template") {
            effect["template"] = json!({ "sourceNoteId": template, "date": day });
        }
        Ok(effect)
    }

    /// Marks for `count` days from `from`, and the notes on `selected`.
    fn days_for(&self, from: &str, count: u64, selected: &str) -> Result<Value, String> {
        let count = count.min(MAX_DAYS);
        let start = self.noon(from);
        let mut shown = Vec::new();
        for i in 0..count {
            let timestamp = host(clock::add(&start, i as i64, TimeUnit::Day))?;
            shown.push(host(clock::format(&timestamp, "YYYY-MM-DD", None))?);
        }
        let last = shown.last().cloned().unwrap_or_default();
        // The days shown, and the selected day when it is not one of them:
        // a note marked for a day in between is an ordinary note here.
        let mut daily = self.daily_notes(from, &last)?;
        if !(from..=last.as_str()).contains(&selected) {
            daily.extend(self.daily_notes(selected, selected)?);
        }

        // A daily note is not one of the other notes on the days it was
        // created or edited, its own included.
        let others = |first: &str, last: &str| -> Result<HashMap<String, u32>, String> {
            let mut counts: HashMap<String, u32> = host(notes::count_by_day(&notes::DayRange {
                first: first.into(),
                last: last.into(),
            }))?
            .into_iter()
            .map(|c| (c.day, c.notes))
            .collect();
            for note in daily.values() {
                for day in [&note.created_day, &note.modified_day]
                    .into_iter()
                    .collect::<HashSet<_>>()
                {
                    if let Some(count) = counts.get_mut(day) {
                        *count = count.saturating_sub(1);
                    }
                }
            }
            Ok(counts)
        };
        let counts = others(from, &last)?;

        let mut days = Vec::new();
        for key in &shown {
            days.push(json!({
                "date": key,
                "daily": daily.contains_key(key),
                "notes": counts.get(key).copied().unwrap_or(0),
            }));
        }

        let total = if (from..=last.as_str()).contains(&selected) {
            counts.get(selected).copied()
        } else {
            others(selected, selected)?.get(selected).copied()
        }
        .unwrap_or(0) as usize;
        let excluded: HashSet<&str> = daily.values().map(|d| d.note.id.as_str()).collect();
        let listed: Vec<Value> = host(notes::query(&notes::NoteQuery {
            folder: None,
            days: Some(notes::DayRange {
                first: selected.into(),
                last: selected.into(),
            }),
            titles: None,
            limit: Some((MAX_LISTED + excluded.len()) as u32),
        }))?
        .iter()
        .filter(|d| !excluded.contains(d.note.id.as_str()))
        .take(MAX_LISTED)
        .map(|d| {
            let mut row = summary(&d.note);
            row["edited"] = json!(d.created_day != selected);
            row
        })
        .collect();
        Ok(json!({
            "days": days,
            "selected": {
                "date": selected,
                "daily": daily.get(selected).map(|d| summary(&d.note)),
                "more": total.saturating_sub(listed.len()),
                "notes": listed,
            },
        }))
    }
}

impl Journal<'_> {
    /// The daily note of each day from `first` to `last` that has one: of the
    /// notes marked with the day, the one created first, then the lowest id.
    fn daily_notes(
        &self,
        first: &str,
        last: &str,
    ) -> Result<HashMap<String, notes::DatedNote>, String> {
        let found = host(note_data::find(
            DAY_KEY,
            &json!(first).to_string(),
            &json!(last).to_string(),
        ))?;
        let mut daily: HashMap<String, notes::DatedNote> = HashMap::new();
        for found in found {
            let Ok(day) = serde_json::from_str::<String>(&found.value) else {
                continue;
            };
            let Some(note) = host(notes::get(&found.note))? else {
                continue;
            };
            let first = daily
                .get(&day)
                .is_none_or(|kept| (&note.created, &note.id) < (&kept.note.created, &kept.note.id));
            if first {
                let local_day = |at: &str| host(clock::format(at, "YYYY-MM-DD", None));
                let dated = notes::DatedNote {
                    created_day: local_day(&note.created)?,
                    modified_day: local_day(&note.modified)?,
                    note,
                };
                daily.insert(day, dated);
            }
        }
        Ok(daily)
    }
}

fn summary(note: &NoteMeta) -> Value {
    let folder = note.folder_path.rsplit(" / ").next().unwrap_or_default();
    json!({
        "id": note.id,
        "title": note.title,
        "kind": note.kind,
        "folder": folder,
    })
}

struct Plugin;
impl Guest for Plugin {
    fn invoke(export: String, input: String) -> Result<String, String> {
        let input: Value = serde_json::from_str(&input).map_err(|e| e.to_string())?;
        let journal = Journal::new(&input);
        let output = match export.as_str() {
            "$exports" => json!(["openToday", "render", "onEvent"]),
            "render" => journal.render()?,
            "onEvent" => journal.on_event()?,
            "openToday" => journal.open_day(&journal.today()?)?,
            _ => return Err(format!("unknown export {export}")),
        };
        Ok(output.to_string())
    }
}
export!(Plugin);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_must_be_iso_dates() {
        assert_eq!(day(&json!("2026-11-23"), "d").unwrap(), "2026-11-23");
        for bad in [
            json!("2026-1-23"),
            json!("2026/11/23"),
            json!(20261123),
            json!(null),
        ] {
            assert!(day(&bad, "d").is_err(), "{bad}");
        }
    }

    #[test]
    fn a_path_format_splits_on_slashes_outside_literals() {
        assert_eq!(
            path_parts("YYYY/MM-MMM/YYYY-MM-DD"),
            ["YYYY", "MM-MMM", "YYYY-MM-DD"]
        );
        assert_eq!(path_parts("[A/B] YYYY"), ["[A/B] YYYY"]);
        assert_eq!(path_parts("YYYY[/]MM/DD"), ["YYYY[/]MM", "DD"]);
        assert_eq!(path_parts("/YYYY//DD/"), ["", "YYYY", "", "DD", ""]);
    }

    #[test]
    fn offset_reads_the_timestamp_suffix() {
        assert_eq!(offset("2026-11-23T08:00:00.123+01:00"), "+01:00");
        assert_eq!(offset("2026-11-23T08:00:00-05:30"), "-05:30");
        assert_eq!(offset("2026-11-23T08:00:00Z"), "Z");
        assert_eq!(offset(""), "Z");
    }
}
