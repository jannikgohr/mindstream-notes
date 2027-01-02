//! Files in requests and answers. One comes as it is or as base64 in JSON.

use base64::alphabet::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use base64::Engine;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use mindstream_storage_core::import::DEFAULT_MAX_ATTACHMENT_BYTES;
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::Cursor;

use super::drawing;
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

impl Size {
    pub(super) fn or(self, side: u32) -> Self {
        Self {
            max_size: self.max_size.or(Some(side)),
        }
    }
}

pub(super) fn as_address(mime: &str, file: &[u8]) -> String {
    format!("data:{mime};base64,{}", BASE64.encode(file))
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
        let Sent { data } = serde_json::from_slice(body)
            .or_else(|err| invalid(format!("the request body: {err}")))?;
        from_base64(&data)?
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

/// Takes a `data:` address too.
pub(super) fn from_base64(data: &str) -> AppResult<Vec<u8>> {
    let inside = data.strip_prefix("data:").and_then(|d| d.split_once(','));
    let mut data = inside.map_or(data, |(_, data)| data).to_string();
    data.retain(|c| !c.is_whitespace());
    BASE64
        .decode(data)
        .or_else(|err| invalid(format!("data is not base64: {err}")))
}

pub(super) fn decoded(file: &[u8]) -> Option<(ImageFormat, DynamicImage)> {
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
    if kept_as == "image/svg+xml" {
        if let Some(png) = drawing::picture::svg(file, max).and_then(|it| it.encode_png().ok()) {
            return Ok(answer("image/png", &png));
        }
    }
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
