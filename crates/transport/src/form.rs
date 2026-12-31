//! A body with files.

use http::header::{CONTENT_TYPE, InvalidHeaderValue};
use http::{HeaderValue, Method};
use uuid::Uuid;

use crate::TransportRequest;

/// A form with fields and files, as a browser sends it: `multipart/form-data`.
///
/// ```
/// use agent_framework_transport::Form;
///
/// let mut form = Form::new();
/// form.text("purpose", "assistants");
/// form.file("file", "notes.txt", Some("text/plain"), b"Buy milk.");
/// let request = form.into_request("files")?;
/// assert_eq!(request.path, "files");
/// # Ok::<(), http::header::InvalidHeaderValue>(())
/// ```
pub struct Form {
    /// The line between two parts. Nobody can know it before, so no value and no file can end its own part.
    boundary: String,
    body: Vec<u8>,
}

impl Default for Form {
    fn default() -> Self {
        Self::new()
    }
}

impl Form {
    /// An empty form.
    #[must_use]
    pub fn new() -> Self {
        Self {
            boundary: Uuid::new_v4().simple().to_string(),
            body: Vec::new(),
        }
    }

    /// Adds a field. The value goes out as it is.
    pub fn text(&mut self, name: &str, value: &str) {
        self.part(
            &format!("name=\"{}\"", quoted(name)),
            None,
            value.as_bytes(),
        );
    }

    /// Adds a file. Without a media type, or with one that cannot be in a header, the type is `application/octet-stream`.
    pub fn file(&mut self, name: &str, file_name: &str, media_type: Option<&str>, content: &[u8]) {
        let names = format!(
            "name=\"{}\"; filename=\"{}\"",
            quoted(name),
            quoted(file_name)
        );
        let is_plain =
            |text: &&str| !text.is_empty() && text.bytes().all(|b| matches!(b, b' '..=b'~'));
        let media_type = media_type.filter(is_plain);
        let media_type = media_type.unwrap_or("application/octet-stream");
        self.part(&names, Some(media_type), content);
    }

    fn part(&mut self, names: &str, media_type: Option<&str>, content: &[u8]) {
        let kind = media_type.map(|kind| format!("Content-Type: {kind}\r\n"));
        let head = format!(
            "--{}\r\nContent-Disposition: form-data; {names}\r\n{}\r\n",
            self.boundary,
            kind.unwrap_or_default(),
        );
        self.body.reserve(head.len() + content.len() + 64);
        self.body.extend_from_slice(head.as_bytes());
        self.body.extend_from_slice(content);
        self.body.extend_from_slice(b"\r\n");
    }

    /// The `POST` request that sends the form to this path.
    ///
    /// # Errors
    ///
    /// The media type of the form is no header value. That does not happen.
    pub fn into_request(
        mut self,
        path: impl Into<String>,
    ) -> Result<TransportRequest, InvalidHeaderValue> {
        let end = format!("--{}--\r\n", self.boundary);
        self.body.extend_from_slice(end.as_bytes());
        let media_type = format!("multipart/form-data; boundary={}", self.boundary);
        let media_type = HeaderValue::from_str(&media_type)?;
        let mut request = TransportRequest::new(Method::POST, path, self.body);
        request.headers.insert(CONTENT_TYPE, media_type);
        Ok(request)
    }
}

/// A name between quotes. It can come from a person, and it must not end the quotes or start a new line. A browser writes it in the same way.
fn quoted(name: &str) -> String {
    let name = name.replace('"', "%22");
    name.replace('\r', "%0D").replace('\n', "%0A")
}
