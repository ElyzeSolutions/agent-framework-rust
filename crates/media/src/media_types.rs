//! Media types and the endings of file names.

/// The first ending of a media type is the one for a new file.
const TYPES: [(&str, &[&str]); 47] = [
    ("application/gzip", &["gz"]),
    ("application/json", &["json"]),
    ("application/msword", &["doc"]),
    ("application/pdf", &["pdf"]),
    ("application/rtf", &["rtf"]),
    ("application/vnd.ms-excel", &["xls"]),
    ("application/vnd.ms-powerpoint", &["ppt"]),
    (
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        &["pptx"],
    ),
    (
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        &["xlsx"],
    ),
    (
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        &["docx"],
    ),
    ("application/x-7z-compressed", &["7z"]),
    ("application/x-tar", &["tar"]),
    ("application/x-ndjson", &["jsonl", "ndjson"]),
    ("application/xml", &["xml"]),
    ("application/yaml", &["yaml", "yml"]),
    ("application/zip", &["zip"]),
    ("audio/aac", &["aac"]),
    ("audio/basic", &["au"]),
    ("audio/flac", &["flac"]),
    ("audio/mp4", &["m4a"]),
    ("audio/mpeg", &["mp3", "mpga"]),
    ("audio/ogg", &["ogg", "oga"]),
    ("audio/opus", &["opus"]),
    ("audio/pcm", &["pcm"]),
    ("audio/wav", &["wav"]),
    ("audio/webm", &["weba"]),
    ("image/avif", &["avif"]),
    ("image/bmp", &["bmp"]),
    ("image/gif", &["gif"]),
    ("image/heic", &["heic"]),
    ("image/jpeg", &["jpg", "jpeg"]),
    ("image/png", &["png"]),
    ("image/svg+xml", &["svg"]),
    ("image/tiff", &["tiff", "tif"]),
    ("image/webp", &["webp"]),
    ("text/calendar", &["ics"]),
    ("text/css", &["css"]),
    ("text/csv", &["csv"]),
    ("text/html", &["html", "htm"]),
    ("text/javascript", &["js", "mjs"]),
    ("text/markdown", &["md", "markdown"]),
    ("text/plain", &["txt", "log", "text"]),
    ("text/tab-separated-values", &["tsv"]),
    ("text/x-python", &["py"]),
    ("video/mp4", &["mp4"]),
    ("video/quicktime", &["mov"]),
    ("video/webm", &["webm"]),
];

/// The media type for the name of a file, from its ending. Nothing for an ending that is not known.
#[must_use]
pub fn media_type_of(file_name: &str) -> Option<&'static str> {
    let (_, ending) = file_name.rsplit_once('.')?;
    let is_known = |known: &&str| known.eq_ignore_ascii_case(ending);
    let mut types = TYPES.iter();
    let (media_type, _) = types.find(|(_, endings)| endings.iter().any(is_known))?;
    Some(media_type)
}

/// The usual ending of a file with this media type, without a point. Nothing for a type that is not known.
#[must_use]
pub fn extension_of(media_type: &str) -> Option<&'static str> {
    let (name, _) = media_type.split_once(';').unwrap_or((media_type, ""));
    let name = name.trim();
    let mut types = TYPES.iter();
    let (_, endings) = types.find(|(known, _)| known.eq_ignore_ascii_case(name))?;
    endings.first().copied()
}
