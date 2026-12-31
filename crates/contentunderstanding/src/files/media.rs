//! The media types that the service can read.

use agent_framework_core::types::detect_media_type;

const WORD: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
const EXCEL: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
const POWERPOINT: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.presentation";
/// How many bytes at the start of a file say what it is.
const START: usize = 8 * 1024;

/// Each media type with the ends of its file names.
const SUPPORTED: [(&str, &[&str]); 44] = [
    ("application/pdf", &["pdf"]),
    ("image/jpeg", &["jpg", "jpeg", "jpe"]),
    ("image/png", &["png"]),
    ("image/tiff", &["tif", "tiff"]),
    ("image/bmp", &["bmp"]),
    ("image/heif", &["heif"]),
    ("image/heic", &["heic"]),
    (WORD, &["docx"]),
    (EXCEL, &["xlsx"]),
    (POWERPOINT, &["pptx"]),
    ("text/plain", &["txt", "text"]),
    ("text/html", &["html", "htm"]),
    ("text/markdown", &["md", "markdown"]),
    ("text/rtf", &["rtf"]),
    ("text/xml", &["xml"]),
    ("application/xml", &[]),
    ("message/rfc822", &["eml"]),
    ("application/vnd.ms-outlook", &["msg"]),
    ("audio/wav", &["wav"]),
    ("audio/mpeg", &["mp3", "mp2"]),
    ("audio/mp3", &[]),
    ("audio/mp4", &["m4a"]),
    ("audio/m4a", &[]),
    ("audio/flac", &["flac"]),
    ("audio/ogg", &["ogg", "oga"]),
    ("audio/opus", &["opus"]),
    ("audio/webm", &["weba"]),
    ("audio/x-ms-wma", &["wma"]),
    ("audio/aac", &["aac"]),
    ("audio/amr", &["amr"]),
    ("audio/3gpp", &["3gp"]),
    ("video/mp4", &["mp4", "m4v"]),
    ("video/quicktime", &["mov", "qt"]),
    ("video/x-msvideo", &["avi"]),
    ("video/webm", &["webm"]),
    ("video/x-flv", &["flv"]),
    ("video/x-ms-wmv", &["wmv"]),
    ("video/x-ms-asf", &["asf"]),
    ("video/x-matroska", &["mkv"]),
    // Other names of types above. The service gets the first name.
    ("audio/x-wav", &[]),
    ("audio/x-flac", &[]),
    ("audio/x-m4a", &[]),
    ("video/x-m4v", &[]),
    ("application/rtf", &[]),
];

/// The media types of files that the service can read.
#[derive(Debug, Clone, Copy)]
pub struct MediaTypes;

impl MediaTypes {
    /// True when the service can read files of this type.
    #[must_use]
    pub fn contains(media_type: &str) -> bool {
        Self::known(media_type).is_some()
    }

    /// The type as the service wants it: without parameters and with its usual name.
    pub(super) fn known(media_type: &str) -> Option<&'static str> {
        let name = media_type.split(';').next().unwrap_or_default().trim();
        let is_same = |(known, _): &&(&str, _)| known.eq_ignore_ascii_case(name);
        SUPPORTED
            .iter()
            .find(is_same)
            .map(|(known, _)| match *known {
                "audio/x-wav" => "audio/wav",
                "audio/x-flac" => "audio/flac",
                "audio/x-m4a" => "audio/mp4",
                "video/x-m4v" => "video/mp4",
                "application/rtf" => "text/rtf",
                known => known,
            })
    }

    /// True for a type that does not say what the file is.
    pub(super) fn says_nothing(media_type: &str) -> bool {
        let name = media_type.split(';').next().unwrap_or_default().trim();
        name.is_empty() || name.eq_ignore_ascii_case("application/octet-stream")
    }

    /// The type of a file from its first bytes, or else from its name.
    pub(super) fn detect(data: &[u8], name: Option<&str>) -> Option<&'static str> {
        let start = data.get(..START).unwrap_or(data);
        if let Some(media_type) = detect_media_type(start).or_else(|| of_bytes(start)) {
            return Self::known(media_type);
        }
        let (_, end) = name?.rsplit_once('.')?;
        let has_end =
            |(_, ends): &&(_, &[&str])| ends.iter().any(|known| known.eq_ignore_ascii_case(end));
        let (found, _) = SUPPORTED.iter().find(has_end)?;
        // A ZIP file is an Office file only when its name says so.
        let is_office = [WORD, EXCEL, POWERPOINT].contains(found);
        (is_office || !data.starts_with(b"PK\x03\x04")).then_some(*found)
    }
}

/// The marks of files that a message to a model rarely has.
fn of_bytes(start: &[u8]) -> Option<&'static str> {
    let has = |mark: &[u8]| start.windows(mark.len()).any(|window| window == mark);
    Some(if start.get(4..8) == Some(b"ftyp") {
        return of_brands(start);
    } else if start.starts_with(b"II*\0") || start.starts_with(b"MM\0*") {
        "image/tiff"
    } else if start.starts_with(b"\x1a\x45\xdf\xa3") && has(b"webm") {
        "video/webm"
    } else if start.starts_with(b"\x1a\x45\xdf\xa3") && has(b"matroska") {
        "video/x-matroska"
    } else if start.starts_with(b"RIFF") && start.get(8..12) == Some(b"AVI ") {
        "video/x-msvideo"
    } else if start.starts_with(b"\x30\x26\xb2\x75\x8e\x66\xcf\x11\xa6\xd9") {
        "video/x-ms-wmv"
    } else if start.starts_with(b"FLV\x01") {
        "video/x-flv"
    } else if start.starts_with(b"#!AMR\n") {
        "audio/amr"
    } else if start.starts_with(b"\xff\xf1") || start.starts_with(b"\xff\xf9") {
        "audio/aac"
    } else if start.starts_with(b"{\\rtf") {
        "text/rtf"
    } else if start.starts_with(b"PK\x03\x04") && has(b"word/") {
        WORD
    } else if start.starts_with(b"PK\x03\x04") && has(b"xl/") {
        EXCEL
    } else if start.starts_with(b"PK\x03\x04") && has(b"ppt/") {
        POWERPOINT
    } else {
        return None;
    })
}

/// Files of the family of MP4 say in their first box what they are, and what else can read them.
fn of_brands(start: &[u8]) -> Option<&'static str> {
    let size = start
        .first_chunk::<4>()
        .map(|size| u32::from_be_bytes(*size));
    let size = usize::try_from(size?).ok()?.min(start.len());
    let first = start.get(8..12)?;
    let others = start.get(16..size).unwrap_or_default();
    let has = |brand: &[u8]| {
        first == brand || others.as_chunks::<4>().0.iter().any(|other| other == brand)
    };
    Some(
        if first == b"heic" || ([b"mif1", b"msf1"].contains(&first.first_chunk()?) && has(b"heic"))
        {
            "image/heic"
        } else if first.starts_with(b"M4A") {
            "audio/mp4"
        } else if first == b"qt  " {
            "video/quicktime"
        } else if first.starts_with(b"M4V")
            || [b"isom", b"mp41", b"mp42"].iter().any(|brand| has(*brand))
        {
            "video/mp4"
        } else {
            return None;
        },
    )
}
