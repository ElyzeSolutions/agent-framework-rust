//! The body of an answer as a text, with a limit for each step.

use std::io::Read;

use agent_framework_core::types::{Error, ErrorKind, Result};
use flate2::bufread::GzDecoder;
use flate2::{Decompress, FlushDecompress, Status};
use http::header::{CONTENT_ENCODING, CONTENT_TYPE};
use http::{HeaderMap, Method, StatusCode};

/// The most encodings one after the other.
const MAX_STEPS: usize = 4;

/// The room for the first part of a decoded body.
const FIRST: usize = 4096;

fn invalid(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

pub(super) fn too_long() -> Error {
    invalid("The HTTP response body exceeds the configured limit")
}

/// True when such an answer has no body, whatever its headers say.
fn has_no_body(method: &Method, status: StatusCode) -> bool {
    method == Method::HEAD
        || status.is_informational()
        || matches!(status.as_u16(), 204 | 205 | 304)
        || (method == Method::CONNECT && status.is_success())
}

/// The encodings of an answer in the order in which the server used them.
///
/// # Errors
///
/// There are too many, or one is unknown.
pub(super) fn steps(
    method: &Method,
    status: StatusCode,
    headers: &HeaderMap,
) -> Result<Vec<Encoding>> {
    if has_no_body(method, status) {
        return Ok(Vec::new());
    }
    let values = headers.get_all(CONTENT_ENCODING).iter();
    let names = values.flat_map(|value| value.to_str().unwrap_or("?").split(','));
    let mut steps = Vec::new();
    for name in names.map(str::trim) {
        match name.to_ascii_lowercase().as_str() {
            "" | "identity" => {}
            "gzip" => steps.push(Encoding::Gzip),
            "deflate" => steps.push(Encoding::Deflate),
            _ => {
                return Err(invalid(
                    "The HTTP response has an unsupported content encoding",
                ));
            }
        }
        if steps.len() > MAX_STEPS {
            return Err(invalid("The HTTP response has too many content encodings"));
        }
    }
    Ok(steps)
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Encoding {
    Gzip,
    Deflate,
}

/// Takes the encodings away, the last one first.
///
/// # Errors
///
/// A step is longer than `limit` bytes, or a part is broken, missing or too much.
pub(super) fn decode(mut body: Vec<u8>, steps: &[Encoding], limit: usize) -> Result<Vec<u8>> {
    for step in steps.iter().rev() {
        body = match step {
            Encoding::Gzip => gzip(&body, limit)?,
            // The standard says that a zlib header is there, but some servers send none.
            Encoding::Deflate => match deflate(&body, true, limit) {
                Err(Failure::Broken | Failure::Incomplete) => deflate(&body, false, limit),
                first => first,
            }
            .map_err(|failure| match failure {
                Failure::TooLong => too_long(),
                Failure::Incomplete => incomplete(),
                Failure::Broken => broken(),
            })?,
        };
    }
    Ok(body)
}

fn incomplete() -> Error {
    invalid("Incomplete HTTP response content encoding")
}

fn broken() -> Error {
    invalid("Broken HTTP response content encoding")
}

fn gzip(body: &[u8], limit: usize) -> Result<Vec<u8>> {
    let mut decoder = GzDecoder::new(body);
    let mut decoded = Vec::new();
    let most = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
    let read = (&mut decoder).take(most).read_to_end(&mut decoded);
    if decoded.len() > limit {
        return Err(too_long());
    }
    read.map_err(|error| match error.kind() {
        std::io::ErrorKind::UnexpectedEof => incomplete(),
        _ => broken(),
    })?;
    if !decoder.into_inner().is_empty() {
        let text = "Unexpected data after HTTP response content encoding";
        return Err(invalid(text));
    }
    Ok(decoded)
}

enum Failure {
    TooLong,
    Incomplete,
    Broken,
}

fn deflate(body: &[u8], has_header: bool, limit: usize) -> Result<Vec<u8>, Failure> {
    let mut decoder = Decompress::new(has_header);
    let mut decoded = Vec::with_capacity(FIRST);
    loop {
        let read = usize::try_from(decoder.total_in()).unwrap_or(usize::MAX);
        let rest = body.get(read..).unwrap_or_default();
        let length = decoded.len();
        let status = decoder.decompress_vec(rest, &mut decoded, FlushDecompress::None);
        if decoded.len() > limit {
            return Err(Failure::TooLong);
        }
        let before = read;
        let read = usize::try_from(decoder.total_in()).unwrap_or(usize::MAX);
        match status.map_err(|_| Failure::Broken)? {
            Status::StreamEnd if read == body.len() => return Ok(decoded),
            Status::StreamEnd => return Err(Failure::Broken),
            Status::Ok | Status::BufError => {
                let is_full = decoded.len() == decoded.capacity();
                if !is_full && decoded.len() == length && read == before {
                    return Err(Failure::Incomplete);
                }
                if is_full {
                    // The room doubles, but it never grows far over the limit.
                    let more = decoded.len().min(limit.saturating_sub(decoded.len()));
                    decoded.reserve_exact(more.max(1));
                }
            }
        }
    }
}

/// The text of a body in the character set of its type. Without a known one it is UTF-8, and a wrong byte becomes `�`.
pub(super) fn text(body: Vec<u8>, headers: &HeaderMap) -> String {
    let kind = headers
        .get(CONTENT_TYPE)
        .and_then(|kind| kind.to_str().ok());
    let mut fields = kind.unwrap_or_default().split(';').skip(1);
    let set = fields.find_map(|field| {
        let (name, value) = field.split_once('=')?;
        name.trim().eq_ignore_ascii_case("charset").then_some(value)
    });
    let set = set.unwrap_or_default().trim().trim_matches('"');
    if ["iso-8859-1", "latin1", "latin-1"]
        .iter()
        .any(|one| set.eq_ignore_ascii_case(one))
    {
        return body.into_iter().map(char::from).collect();
    }
    String::from_utf8(body)
        .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
}
