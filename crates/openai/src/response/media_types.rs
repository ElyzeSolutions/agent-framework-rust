//! The media type that the name of a file stands for.
//!
//! Python asks the system too, so its answer depends on the machine. Here it is the same everywhere: the list of Python 3.13 itself,
//! and the office and text formats that it leaves to the system.

/// The media type of a file with this name.
pub(super) fn of_name(name: &str) -> Option<&'static str> {
    let name = name.rsplit('/').next()?;
    let (stem, ending) = name.rsplit_once('.')?;
    if stem.trim_start_matches('.').is_empty() {
        // `.profile` is a name and no ending.
        return None;
    }
    let ending = ending.to_ascii_lowercase();
    let known = TYPES
        .iter()
        .find(|(endings, _)| endings.split(' ').any(|known| known == ending));
    known.map(|(_, media_type)| *media_type)
}

/// The media type of the file behind an address. The host is no name of a file.
pub(super) fn of_address(address: &str) -> Option<&'static str> {
    let path = address.split(['?', '#', ';']).next()?;
    let path = match path.split_once("://") {
        Some((_, rest)) => rest.split_once('/')?.1,
        None => path,
    };
    of_name(path)
}

const TYPES: [(&str, &str); 91] = [
    ("pdf", "application/pdf"),
    ("txt text log bat c h ksh pl srt", "text/plain"),
    ("csv", "text/csv"),
    ("tsv", "text/tab-separated-values"),
    ("md markdown", "text/markdown"),
    ("htm html", "text/html"),
    ("css", "text/css"),
    ("js mjs", "text/javascript"),
    ("xml", "text/xml"),
    ("xsl rdf wsdl xpdl", "application/xml"),
    ("rtf", "text/rtf"),
    ("rtx", "text/richtext"),
    ("py", "text/x-python"),
    ("rst", "text/x-rst"),
    ("etx", "text/x-setext"),
    ("sgm sgml", "text/x-sgml"),
    ("vcf", "text/x-vcard"),
    ("vtt", "text/vtt"),
    ("n3", "text/n3"),
    ("ics", "text/calendar"),
    ("eml mht mhtml nws", "message/rfc822"),
    ("json", "application/json"),
    ("webmanifest", "application/manifest+json"),
    ("yaml yml", "application/yaml"),
    ("nq", "application/n-quads"),
    ("nt", "application/n-triples"),
    ("trig", "application/trig"),
    ("zip", "application/zip"),
    ("tar", "application/x-tar"),
    ("gtar", "application/x-gtar"),
    ("ustar", "application/x-ustar"),
    ("gz tgz", "application/gzip"),
    ("7z", "application/x-7z-compressed"),
    ("doc dot wiz", "application/msword"),
    ("xls xlb", "application/vnd.ms-excel"),
    ("ppt pot ppa pps pwz", "application/vnd.ms-powerpoint"),
    (
        "docx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ),
    (
        "xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ),
    (
        "pptx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ),
    ("odt", "application/vnd.oasis.opendocument.text"),
    ("ods", "application/vnd.oasis.opendocument.spreadsheet"),
    ("epub", "application/epub+zip"),
    ("ps ai eps", "application/postscript"),
    ("tex", "application/x-tex"),
    ("latex", "application/x-latex"),
    ("texi texinfo", "application/x-texinfo"),
    ("dvi", "application/x-dvi"),
    ("sh", "application/x-sh"),
    ("csh", "application/x-csh"),
    ("tcl", "application/x-tcl"),
    ("pyc pyo", "application/x-python-code"),
    ("h5", "application/x-hdf5"),
    ("hdf", "application/x-hdf"),
    ("cdf nc", "application/x-netcdf"),
    ("p12 pfx", "application/x-pkcs12"),
    ("p7c", "application/pkcs7-mime"),
    ("wasm", "application/wasm"),
    ("m3u m3u8", "application/vnd.apple.mpegurl"),
    ("png", "image/png"),
    ("jpg jpeg jpe", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("avif", "image/avif"),
    ("bmp", "image/bmp"),
    ("svg", "image/svg+xml"),
    ("tif tiff", "image/tiff"),
    ("ico", "image/vnd.microsoft.icon"),
    ("heic", "image/heic"),
    ("heif", "image/heif"),
    ("ief", "image/ief"),
    ("pnm", "image/x-portable-anymap"),
    ("pbm", "image/x-portable-bitmap"),
    ("pgm", "image/x-portable-graymap"),
    ("ppm", "image/x-portable-pixmap"),
    ("mp3 mp2", "audio/mpeg"),
    ("wav", "audio/x-wav"),
    ("aac adts loas ass", "audio/aac"),
    ("opus", "audio/opus"),
    ("aif aifc aiff", "audio/x-aiff"),
    ("au snd", "audio/basic"),
    ("3gp 3gpp", "audio/3gpp"),
    ("3g2 3gpp2", "audio/3gpp2"),
    ("m4a", "audio/mp4"),
    ("mp4 m4v", "video/mp4"),
    ("mpeg m1v mpa mpe mpg", "video/mpeg"),
    ("mov qt", "video/quicktime"),
    ("webm", "video/webm"),
    ("avi", "video/x-msvideo"),
    ("movie", "video/x-sgi-movie"),
    ("rgb", "image/x-rgb"),
    ("bin a dll exe o obj so", "application/octet-stream"),
];
