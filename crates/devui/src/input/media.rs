//! The media type of a file in a request.

/// The endings with their types. Each system knows other ones, so the list is here.
const TYPES: &[(&str, &str)] = &[
    ("aac", "audio/aac"),
    ("avi", "video/x-msvideo"),
    ("bmp", "image/bmp"),
    ("css", "text/css"),
    ("csv", "text/csv"),
    ("doc", "application/msword"),
    (
        "docx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ),
    ("flac", "audio/flac"),
    ("gif", "image/gif"),
    ("gz", "application/gzip"),
    ("heic", "image/heic"),
    ("heif", "image/heif"),
    ("htm", "text/html"),
    ("html", "text/html"),
    ("ico", "image/vnd.microsoft.icon"),
    ("jpeg", "image/jpeg"),
    ("jpg", "image/jpeg"),
    ("js", "text/javascript"),
    ("json", "application/json"),
    ("m4a", "audio/mp4"),
    ("md", "text/markdown"),
    ("mov", "video/quicktime"),
    ("mp3", "audio/mpeg"),
    ("mp4", "video/mp4"),
    ("mpeg", "video/mpeg"),
    ("mpg", "video/mpeg"),
    ("oga", "audio/ogg"),
    ("ogg", "audio/ogg"),
    ("opus", "audio/opus"),
    ("pdf", "application/pdf"),
    ("png", "image/png"),
    ("ppt", "application/vnd.ms-powerpoint"),
    (
        "pptx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ),
    ("py", "text/x-python"),
    ("rtf", "application/rtf"),
    ("svg", "image/svg+xml"),
    ("tar", "application/x-tar"),
    ("tif", "image/tiff"),
    ("tiff", "image/tiff"),
    ("tsv", "text/tab-separated-values"),
    ("txt", "text/plain"),
    ("wav", "audio/wav"),
    ("webm", "video/webm"),
    ("webp", "image/webp"),
    ("xls", "application/vnd.ms-excel"),
    (
        "xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ),
    ("xml", "text/xml"),
    ("zip", "application/zip"),
];

/// The media type of a file: the one of its data URI, or the one of the ending of its name or address.
#[must_use]
pub fn infer_media_type(filename: Option<&str>, uri: Option<&str>, default: &str) -> String {
    if let Some(data) = uri.and_then(|uri| uri.strip_prefix("data:")) {
        let kind = data.split([';', ',']).next().unwrap_or_default();
        if kind.contains('/') {
            return kind.to_owned();
        }
    }
    let path = uri.map(path_of);
    let known = [filename, path].into_iter().flatten().find_map(|name| {
        let (_, ending) = name.rsplit_once('.')?;
        let ending = ending.to_ascii_lowercase();
        let mut types = TYPES.iter();
        types.find_map(|(known, kind)| (*known == ending).then_some(*kind))
    });
    known.unwrap_or(default).to_owned()
}

/// The path of an address, without the question and the place in the page. A data URI has none.
pub(crate) fn path_of(uri: &str) -> &str {
    if uri.starts_with("data:") {
        return "";
    }
    let rest = uri.split_once("://").map_or(uri, |(_, rest)| rest);
    let path = rest.find('/').and_then(|start| rest.get(start..));
    let path = path.unwrap_or_default();
    path.split(['?', '#']).next().unwrap_or_default()
}
