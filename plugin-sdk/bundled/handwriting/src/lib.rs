//! Shipped handwriting recognition plugin. Sends each changed ink page, as an
//! image, to an OpenAI-compatible chat completions endpoint the user chose,
//! and stores the transcription the model returns.
//!
//! Policy lives here: which pages to read, the prompt, the request and the
//! reply. The host renders pages, sends requests from the endpoint setting's
//! origin, fills in the API key and stores the text.
use serde_json::{json, Value};

wit_bindgen::generate!({ path: "../../wit", world: "mindstream:plugin/plugin" });
use mindstream::plugin::{ink, jobs};

const PROMPT: &str = "You transcribe handwritten notes. Reply with the text on the page and \
nothing else: no commentary, no description of the image, no code fences. Keep the original \
language, line breaks and list structure. Write math in LaTeX between $ signs. If the page has \
no readable text, reply with an empty message.";
const TIMEOUT_MS: u64 = 180_000;

fn setting<'a>(input: &'a Value, key: &str) -> &'a str {
    input["settings"][key].as_str().unwrap_or_default().trim()
}

fn configured(input: &Value) -> bool {
    !setting(input, "endpoint").is_empty() && !setting(input, "model").is_empty()
}

fn host<T>(result: Result<T, mindstream::plugin::types::Error>) -> Result<T, String> {
    use mindstream::plugin::types::Error;
    result.map_err(|e| match e {
        Error::Denied(permission) => format!("permission {permission} was not granted"),
        Error::Invalid(message) | Error::Unavailable(message) | Error::Failed(message) => message,
    })
}

/// Whether a page has strokes that its stored text was not read from.
fn needs_reading(page: &ink::Page) -> bool {
    page.has_strokes
        && page
            .recognized
            .as_ref()
            .is_none_or(|r| r.signature != page.signature)
}

/// A note changed: queue one job per page whose text is missing or outdated.
fn note_changed(input: &Value) -> Result<Value, String> {
    if !configured(input) || !ink::is_active_recognizer() {
        return Ok(Value::Null);
    }
    let note = input["noteId"].as_str().ok_or("noteId is missing")?;
    let pages = host(ink::pages(note))?;
    if !pages.editable {
        return Ok(Value::Null);
    }
    for page in pages.pages.iter().filter(|p| needs_reading(p)) {
        host(jobs::queue(&jobs::Job {
            dedupe_key: format!("{note}:{}", page.id),
            payload: json!({ "noteId": note, "pageId": page.id }).to_string(),
            prepare: "prepare".into(),
            continuation: "recognized".into(),
            note: Some(note.into()),
            page: Some(page.id.clone()),
        }))?;
    }
    Ok(Value::Null)
}

/// The job's turn: render the page and build the request, unless the page
/// was read meanwhile or its text could not be stored.
fn prepare(input: &Value) -> Result<Value, String> {
    if !configured(input) || !ink::is_active_recognizer() {
        return Ok(Value::Null);
    }
    let note = input["payload"]["noteId"]
        .as_str()
        .ok_or("noteId is missing")?;
    let page_id = input["payload"]["pageId"]
        .as_str()
        .ok_or("pageId is missing")?;
    let pages = host(ink::pages(note))?;
    let current = pages.pages.iter().find(|p| p.id == page_id);
    if !pages.editable || !current.is_some_and(needs_reading) {
        return Ok(Value::Null);
    }
    let Some(rendered) = host(ink::render_page(note, page_id))? else {
        return Ok(Value::Null);
    };
    Ok(json!({
        "request": request(
            setting(input, "endpoint"),
            setting(input, "model"),
            &rendered.png,
        ),
        "context": { "signature": rendered.signature },
    }))
}

/// A chat completions request with the page as a PNG data URL.
pub fn request(endpoint: &str, model: &str, png: &[u8]) -> Value {
    let body = json!({
        "model": model,
        "temperature": 0,
        "messages": [
            { "role": "system", "content": PROMPT },
            { "role": "user", "content": [
                { "type": "text", "text": "Transcribe this page." },
                { "type": "image_url", "image_url": {
                    "url": format!("data:image/png;base64,{}", base64(png)),
                } },
            ] },
        ],
    });
    json!({
        "method": "POST",
        "url": format!("{}/chat/completions", endpoint.trim_end_matches('/')),
        "contentType": "application/json",
        "accept": "application/json",
        "headers": [{ "header": "authorization", "fromSetting": "api-key", "prefix": "Bearer " }],
        "body": body.to_string(),
        "timeoutMs": TIMEOUT_MS,
    })
}

/// The transcription in a chat completions reply, or why there is none.
pub fn reply_text(response: &Value) -> Result<String, String> {
    let status = response["status"].as_u64().unwrap_or(0);
    let body: Value =
        serde_json::from_str(response["body"].as_str().unwrap_or_default()).unwrap_or(Value::Null);
    if !(200..300).contains(&status) {
        let detail = body["error"]["message"]
            .as_str()
            .or_else(|| body["error"].as_str())
            .unwrap_or_default();
        // Uncut: the host takes any key the server echoed out of the whole
        // message before it caps the length.
        return Err(if detail.is_empty() {
            format!("the server answered {status}")
        } else {
            format!("the server answered {status}: {detail}")
        });
    }
    let content = &body["choices"][0]["message"]["content"];
    let text = match content {
        Value::String(text) => text.clone(),
        // Some servers return content parts.
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join(""),
        Value::Null if body["choices"][0]["message"].is_object() => String::new(),
        _ => return Err("the reply has no choices[0].message.content".into()),
    };
    Ok(strip_fences(text.trim()).to_string())
}

/// Models sometimes wrap the transcription in a code fence anyway.
fn strip_fences(text: &str) -> &str {
    let Some(inner) = text.strip_prefix("```") else {
        return text;
    };
    let Some(inner) = inner.strip_suffix("```") else {
        return text;
    };
    let inner = inner.split_once('\n').map_or("", |(_, rest)| rest);
    inner.trim()
}

/// The request came back: store the text under the signature it was read from.
fn recognized(input: &Value) -> Result<Value, String> {
    if let Some(error) = input.get("error") {
        return Err(format!(
            "{}: {}",
            error["kind"].as_str().unwrap_or("error"),
            error["message"].as_str().unwrap_or_default()
        ));
    }
    let text = reply_text(&input["response"])?;
    let note = input["payload"]["noteId"]
        .as_str()
        .ok_or("noteId is missing")?;
    let page = input["payload"]["pageId"]
        .as_str()
        .ok_or("pageId is missing")?;
    let signature = input["context"]["signature"]
        .as_str()
        .ok_or("signature is missing")?;
    match ink::set_recognized_text(note, page, signature, &text) {
        Ok(()) => Ok(Value::Null),
        // The page changed or recognition moved elsewhere; a newer event
        // reads the page again where that applies.
        Err(ink::WriteError::Stale)
        | Err(ink::WriteError::NotActiveRecognizer)
        | Err(ink::WriteError::ReadOnly) => Ok(Value::Null),
        Err(ink::WriteError::Denied(permission)) => {
            Err(format!("permission {permission} was not granted"))
        }
        Err(ink::WriteError::Invalid(message)) => Err(message),
    }
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16
            | (*chunk.get(1).unwrap_or(&0) as u32) << 8
            | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

struct Plugin;

impl Guest for Plugin {
    fn invoke(export: String, input: String) -> Result<String, String> {
        let input: Value = serde_json::from_str(&input).map_err(|e| e.to_string())?;
        let output = match export.as_str() {
            "$exports" => json!(["noteChanged", "prepare", "recognized"]),
            "noteChanged" => note_changed(&input)?,
            "prepare" => prepare(&input)?,
            "recognized" => recognized(&input)?,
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
    fn base64_matches_the_standard_alphabet_and_padding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(&[0xff, 0xfe, 0x00, 0x10]), "//4AEA==");
    }

    #[test]
    fn the_request_posts_the_page_to_chat_completions() {
        let request = request("http://localhost:11434/v1/", "llava", b"\x89PNG");
        assert_eq!(request["url"], "http://localhost:11434/v1/chat/completions");
        assert_eq!(request["method"], "POST");
        assert_eq!(request["headers"][0]["fromSetting"], "api-key");
        let body: Value = serde_json::from_str(request["body"].as_str().unwrap()).unwrap();
        assert_eq!(body["model"], "llava");
        assert_eq!(
            body["messages"][1]["content"][1]["image_url"]["url"],
            "data:image/png;base64,iVBORw=="
        );
    }

    fn reply(status: u64, body: Value) -> Value {
        json!({ "status": status, "headers": {}, "body": body.to_string() })
    }

    #[test]
    fn replies_are_read_from_the_first_choice() {
        let text = |content: Value| {
            reply_text(&reply(
                200,
                json!({ "choices": [{ "message": { "content": content } }] }),
            ))
        };
        assert_eq!(
            text(json!("  Buy milk\n- eggs  ")).unwrap(),
            "Buy milk\n- eggs"
        );
        assert_eq!(text(json!("```text\nHello\n```")).unwrap(), "Hello");
        assert_eq!(
            text(json!([{ "type": "text", "text": "a" }, { "type": "text", "text": "b" }]))
                .unwrap(),
            "ab"
        );
        assert_eq!(text(Value::Null).unwrap(), "");
        assert!(reply_text(&reply(200, json!({ "choices": [] }))).is_err());
    }

    #[test]
    fn error_replies_say_what_the_server_said() {
        let err = reply_text(&reply(401, json!({ "error": { "message": "bad key" } })));
        assert_eq!(err.unwrap_err(), "the server answered 401: bad key");
        let err = reply_text(&json!({ "status": 404, "body": "not json" }));
        assert_eq!(err.unwrap_err(), "the server answered 404");
        // Whole, so the host can find an echoed key anywhere in it.
        let long = format!("{} sk-live-123", "x".repeat(400));
        let err = reply_text(&reply(401, json!({ "error": { "message": long } })));
        assert!(err.unwrap_err().ends_with("sk-live-123"));
    }
}
