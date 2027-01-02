//! What a note shows besides text: the images in it, and the pages of a
//! handwritten one. A file comes as it is or as base64 in JSON.

use base64::alphabet::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use base64::Engine;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use mindstream_storage_core::handwriting::{self, PageStatus};
use mindstream_storage_core::import::DEFAULT_MAX_ATTACHMENT_BYTES;
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::Cursor;

use super::notes::{invalid, refused};
use super::REASON_TOO_LARGE;
use crate::error::{AppError, AppResult};

const MAX_FILE: usize = DEFAULT_MAX_ATTACHMENT_BYTES as usize;
/// Larger images are sent on smaller, whatever their sides are.
const MAX_SMALL: usize = 2 * 1024 * 1024;

const BASE64: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Size {
    /// The longest side in pixels. Left out, an image comes as it is kept.
    pub max_size: Option<u32>,
}

/// The file in a request.
pub(super) fn sent(body: &[u8]) -> AppResult<Vec<u8>> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Sent {
        data: String,
    }
    // No image or PDF begins with a brace.
    let file = if body.first() == Some(&b'{') {
        let Sent { mut data } = serde_json::from_slice(body)
            .or_else(|err| invalid(format!("the request body: {err}")))?;
        if let Some((_, rest)) = data.strip_prefix("data:").and_then(|d| d.split_once(',')) {
            data = rest.into();
        }
        data.retain(|c| !c.is_whitespace());
        BASE64
            .decode(data)
            .or_else(|err| invalid(format!("data is not base64: {err}")))?
    } else {
        body.to_vec()
    };
    if file.is_empty() {
        return invalid("there is no file in the request");
    }
    if file.len() > MAX_FILE {
        return refused(REASON_TOO_LARGE, "a file can have at most 25 MB");
    }
    Ok(file)
}

fn decoded(file: &[u8]) -> Option<(ImageFormat, DynamicImage)> {
    let reader = ImageReader::new(Cursor::new(file))
        .with_guessed_format()
        .ok()?;
    let format = reader.format()?;
    let mut decoder = reader.into_decoder().ok()?;
    let turned = decoder.orientation().ok()?;
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(turned);
    Some((format, image))
}

/// The type of an image that the app shows on every device.
pub(super) fn image_type(file: &[u8]) -> AppResult<&'static str> {
    match decoded(file) {
        Some((format, _)) => Ok(format.to_mime_type()),
        None => invalid("the file is not a whole PNG, JPEG, GIF or WebP image"),
    }
}

/// An image as an answer has it, at most as large as `size` says.
pub(super) fn picture(file: &[u8], kept_as: &str, size: &Size) -> AppResult<Value> {
    let answer =
        |mime: &str, file: &[u8]| json!({ "mime_type": mime, "data": BASE64.encode(file) });
    let Some(max) = size.max_size.map(|max| max.max(1)) else {
        return Ok(answer(kept_as, file));
    };
    let Some((format, image)) = decoded(file) else {
        return invalid(format!("this file of the type {kept_as} cannot be shown"));
    };
    if image.width().max(image.height()) <= max && file.len() <= MAX_SMALL {
        return Ok(answer(format.to_mime_type(), file));
    }
    let small = if image.width().max(image.height()) > max {
        image.thumbnail(max, max)
    } else {
        image
    };
    let (format, small) = if small.color().has_alpha() {
        (ImageFormat::Png, small)
    } else {
        (ImageFormat::Jpeg, small.into_rgb8().into())
    };
    let mut bytes = Cursor::new(Vec::new());
    small
        .write_to(&mut bytes, format)
        .map_err(|err| AppError::InvalidArg(format!("the image cannot be made smaller: {err}")))?;
    Ok(answer(format.to_mime_type(), bytes.get_ref()))
}

/// The text read from a handwritten note, and how many pages it has.
pub(super) fn handwriting(conn: &Connection, note: &str) -> AppResult<(String, usize)> {
    let pages = handwriting::sheet(conn, note)?;
    let count = pages.len();
    let parts: Vec<_> = (1..)
        .zip(pages)
        .map(|(number, page)| {
            let about = match page.status {
                PageStatus::Current => "",
                PageStatus::Outdated => " (written on since this text was read from it)",
                PageStatus::NotRead => {
                    " (its handwriting has not been turned into text; look at its picture)"
                }
                PageStatus::Blank => " (blank)",
            };
            let text = page.text.unwrap_or_default();
            format!("Page {number}{about}\n\n{}", text.trim())
        })
        .collect();
    Ok((parts.join("\n\n").trim_end().into(), count))
}

/// A picture of one page of a handwritten note, counted from 1.
pub(super) fn page(conn: &Connection, note: &str, number: &str, size: &Size) -> AppResult<Value> {
    let pages = handwriting::sheet(conn, note)?;
    let wanted = number.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
    let Some(page) = wanted.and_then(|at| pages.get(at)) else {
        return Err(AppError::NotFound(format!(
            "there is no page {number}; the note has {}",
            pages.len()
        )));
    };
    let drawn = handwriting::subject(conn, "", note, Some(&page.id))?.and_then(|s| s.render);
    match drawn {
        Some(drawn) => picture(&drawn.png, "image/png", size),
        None => invalid(format!("page {number} is blank")),
    }
}
