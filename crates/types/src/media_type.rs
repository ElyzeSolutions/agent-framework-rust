//! Finds the media type of bytes from their first bytes.
//!
//! This works for images, sound and PDF. Plain text and JSON have no such mark.

use base64::Engine as _;
use base64::alphabet::STANDARD;
use base64::engine::{GeneralPurpose, GeneralPurposeConfig};

use crate::{DataUri, Error, ErrorKind, Result};

/// Python accepts unused bits at the end that are not zero. Data that Python wrote or accepted must stay readable.
pub(crate) const BASE64: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true),
);

/// The sizes that the second header of a BMP file can have. A text can start with `BM` too.
const BMP_HEADERS: [u32; 7] = [12, 40, 52, 56, 64, 108, 124];

/// The media type of these bytes, or nothing when they have no known mark.
#[must_use]
pub fn detect_media_type(data: &[u8]) -> Option<&'static str> {
    let riff = |name: &[u8]| data.starts_with(b"RIFF") && data.get(8..12) == Some(name);
    Some(if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if data.starts_with(b"\xff\xd8\xff") {
        "image/jpeg"
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        "image/gif"
    } else if riff(b"WEBP") {
        "image/webp"
    } else if is_bmp(data) {
        "image/bmp"
    } else if is_svg(data) {
        "image/svg+xml"
    } else if data.starts_with(b"%PDF-") {
        "application/pdf"
    } else if riff(b"WAVE") {
        "audio/wav"
    } else if data.starts_with(b"ID3") || is_mpeg_audio(data) {
        "audio/mpeg"
    } else if data.starts_with(b"OggS") {
        "audio/ogg"
    } else if data.starts_with(b"fLaC") {
        "audio/flac"
    } else {
        return None;
    })
}

/// The media type of data in base64. See [`detect_media_type`].
///
/// # Errors
///
/// The text is not base64.
pub fn detect_media_type_of_base64(data: &str) -> Result<Option<&'static str>> {
    let bytes = BASE64.decode(data).map_err(|error| {
        Error::new(ErrorKind::InvalidValue, "Invalid base64 data provided.").with_source(error)
    })?;
    Ok(detect_media_type(&bytes))
}

/// The media type of the data in a `data:` address. It looks at the data, not at the type that the address names.
///
/// # Errors
///
/// This is not a `data:` address, or its data is not base64.
pub fn detect_media_type_of_data_uri(uri: &str) -> Result<Option<&'static str>> {
    let wrong = |message: &str| Error::new(ErrorKind::InvalidValue, message);
    if !uri.starts_with("data:") || !uri.contains(',') {
        return Err(wrong("Invalid data URI format."));
    }
    let parts = DataUri::parse(uri).map_err(|error| wrong(error.message()))?;
    if !parts.is_base64 {
        return Err(wrong("Data URI must use base64 encoding."));
    }
    detect_media_type_of_base64(parts.payload)
}

fn is_bmp(data: &[u8]) -> bool {
    let size = data.get(14..18).and_then(|size| size.try_into().ok());
    data.starts_with(b"BM")
        && size.is_some_and(|size| BMP_HEADERS.contains(&u32::from_le_bytes(size)))
}

/// An XML document is an image only when it has an `<svg` element near its start.
fn is_svg(data: &[u8]) -> bool {
    let head = trim_start(data.get(..512).unwrap_or(data));
    let head = head.strip_prefix(b"\xef\xbb\xbf").map_or(head, trim_start);
    let is_element = |window: &[u8]| {
        let next = window.strip_prefix(b"<svg").and_then(<[u8]>::first);
        next.is_some_and(|next| is_space(*next) || matches!(next, b'/' | b'>'))
    };
    is_element(head) || (head.starts_with(b"<?xml") && head.windows(5).any(is_element))
}

/// The first two bytes of an MPEG frame: 11 bits that are set, then a version and a layer that are not reserved.
fn is_mpeg_audio(data: &[u8]) -> bool {
    let &[0xff, second, ..] = data else {
        return false;
    };
    second & 0xe0 == 0xe0 && second & 0x18 != 0x08 && second & 0x06 != 0
}

fn trim_start(data: &[u8]) -> &[u8] {
    let start = data.iter().position(|byte| !is_space(*byte));
    start
        .and_then(|start| data.get(start..))
        .unwrap_or_default()
}

/// White space as Python defines it for bytes. The one of Rust has no vertical tab.
const fn is_space(byte: u8) -> bool {
    byte.is_ascii_whitespace() || byte == 0x0b
}
