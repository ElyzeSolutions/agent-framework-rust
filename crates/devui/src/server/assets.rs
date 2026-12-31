//! The web files of the screen. They are part of the program, so no file name of a request reaches the disk.

use axum::response::{IntoResponse as _, Response};
use http::{HeaderMap, StatusCode, Uri};

use crate::refusal::Refusal;

fn missing() -> Response {
    Refusal::detail(StatusCode::NOT_FOUND, "Not Found").into_response()
}

/// Without the files there is no screen.
#[cfg(not(feature = "ui"))]
pub(crate) async fn file(_: Uri, _: HeaderMap) -> Response {
    missing()
}

#[cfg(feature = "ui")]
pub(crate) use files::file;

#[cfg(feature = "ui")]
mod files {
    use std::io::Write as _;
    use std::sync::LazyLock;

    use axum::body::Body;
    use bytes::Bytes;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use http::{HeaderValue, header};
    use sha2::{Digest as _, Sha256};

    use super::{HeaderMap, Response, StatusCode, Uri, missing};
    use axum::response::IntoResponse as _;

    /// One file with its short form.
    struct File {
        name: &'static str,
        kind: HeaderValue,
        plain: Bytes,
        small: Option<Bytes>,
        tag: String,
    }

    static FILES: LazyLock<[File; 4]> = LazyLock::new(|| {
        [
            File::new(
                "index.html",
                "text/html; charset=utf-8",
                include_bytes!("../../ui/index.html"),
            ),
            File::new(
                "agentframework.svg",
                "image/svg+xml",
                include_bytes!("../../ui/agentframework.svg"),
            ),
            File::new(
                "assets/index.js",
                "text/javascript; charset=utf-8",
                include_bytes!("../../ui/assets/index.js"),
            ),
            File::new(
                "assets/index.css",
                "text/css; charset=utf-8",
                include_bytes!("../../ui/assets/index.css"),
            ),
        ]
    });

    impl File {
        fn new(name: &'static str, kind: &'static str, bytes: &'static [u8]) -> Self {
            let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
            let small = encoder.write_all(bytes).and_then(|()| encoder.finish());
            let hash = Sha256::digest(bytes);
            let letters = hash.iter().take(16).map(|byte| format!("{byte:02x}"));
            Self {
                name,
                kind: HeaderValue::from_static(kind),
                plain: Bytes::from_static(bytes),
                small: small.ok().map(Bytes::from),
                tag: letters.collect(),
            }
        }

        fn answer(&self, asked: &HeaderMap) -> Response {
            let small = self.small.as_ref().filter(|_| takes_gzip(asked));
            // The two forms have different bytes, so they have different names too.
            let form = if small.is_some() { "-gz" } else { "" };
            let tag = format!("\"{}{form}\"", self.tag);
            let known = asked.get_all(header::IF_NONE_MATCH).iter();
            let mut known = known.filter_map(|tags| tags.to_str().ok());
            let is_known = known.any(|tags| {
                let mut tags = tags.split(',').map(str::trim);
                tags.any(|one| one == "*" || one.trim_start_matches("W/") == tag)
            });
            let mut answer = if is_known {
                StatusCode::NOT_MODIFIED.into_response()
            } else {
                let body = small.unwrap_or(&self.plain).clone();
                let mut answer = Response::new(Body::from(body));
                let headers = answer.headers_mut();
                headers.insert(header::CONTENT_TYPE, self.kind.clone());
                if small.is_some() {
                    let gzip = HeaderValue::from_static("gzip");
                    headers.insert(header::CONTENT_ENCODING, gzip);
                }
                answer
            };
            let headers = answer.headers_mut();
            // The names of the files stay the same in the next version, so the browser asks each time.
            let cache = HeaderValue::from_static("no-cache");
            headers.insert(header::CACHE_CONTROL, cache);
            let vary = HeaderValue::from_static("accept-encoding");
            headers.append(header::VARY, vary);
            if let Ok(tag) = HeaderValue::from_str(&tag) {
                headers.insert(header::ETAG, tag);
            }
            answer
        }
    }

    /// The browser names `gzip` and does not refuse it with `q=0`.
    fn takes_gzip(asked: &HeaderMap) -> bool {
        let all = asked.get_all(header::ACCEPT_ENCODING).iter();
        let mut all = all
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','));
        all.any(|one| {
            let mut parts = one.split(';').map(str::trim);
            let is_gzip = parts
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case("gzip"));
            let weight = parts.find_map(|part| part.strip_prefix("q="));
            let weight = weight.map_or(1.0, |weight| weight.parse::<f32>().unwrap_or(0.0));
            is_gzip && weight > 0.0
        })
    }

    /// The file with this path. A path without an ending is a place on the screen, which has only one page.
    pub(crate) async fn file(uri: Uri, asked: HeaderMap) -> Response {
        let path = uri.path().trim_start_matches('/');
        // The other versions of the framework have the screen at this address.
        let path = path.strip_prefix("devui/").unwrap_or(path);
        let is_interface = path == "v1" || path.starts_with("v1/");
        let name = if path.contains('.') || path.starts_with("assets") || is_interface {
            path
        } else {
            "index.html"
        };
        let file = FILES.iter().find(|file| file.name == name);
        file.map_or_else(missing, |file| file.answer(&asked))
    }
}
