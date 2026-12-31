//! Writes the form that uploads a file.

use agent_framework_core::types::{Error, Result};
use agent_framework_transport::TransportRequest;
use http::header::{ACCEPT, CONTENT_TYPE};
use http::{HeaderValue, Method};
use uuid::Uuid;

use super::FilePurpose;

/// The request that uploads a file to this path.
pub(super) fn upload(
    path: String,
    name: &str,
    content: &[u8],
    purpose: FilePurpose,
) -> Result<TransportRequest> {
    // Nobody can know it before, so a file cannot end its own part.
    let boundary = Uuid::new_v4().simple().to_string();
    let start = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"purpose\"\r\n\r\n{}\r\n\
         --{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{}\"\r\n\
         Content-Type: application/octet-stream\r\n\r\n",
        purpose.as_str(),
        quoted(name),
    );
    let end = format!("\r\n--{boundary}--\r\n");
    let body = [start.as_bytes(), content, end.as_bytes()].concat();
    let mut request = TransportRequest::new(Method::POST, path, body);
    let media_type = format!("multipart/form-data; boundary={boundary}");
    let media_type = HeaderValue::from_str(&media_type).map_err(Error::other)?;
    request.headers.insert(CONTENT_TYPE, media_type);
    let json = HeaderValue::from_static("application/json");
    request.headers.insert(ACCEPT, json);
    Ok(request)
}

/// A name between quotes. A browser writes it in the same way, so a name cannot add a line to the form.
fn quoted(name: &str) -> String {
    let name = name.replace('"', "%22");
    name.replace('\r', "%0D").replace('\n', "%0A")
}
