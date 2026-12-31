//! The form for files, read as a server reads it.

use agent_framework_transport::{Form, TransportRequest};
use http::Method;

fn boundary(request: &TransportRequest) -> String {
    let kind = request.headers["content-type"].to_str().unwrap();
    let boundary = kind.strip_prefix("multipart/form-data; boundary=");
    boundary.unwrap().to_owned()
}

/// The head and the content of each part.
fn parts(request: &TransportRequest) -> Vec<(String, String)> {
    let line = format!("--{}", boundary(request));
    let body = String::from_utf8(request.body.to_vec()).unwrap();
    let body = body.strip_suffix(&format!("\r\n{line}--\r\n")).unwrap();
    let body = body.strip_prefix(&format!("{line}\r\n")).unwrap();
    let between = format!("\r\n{line}\r\n");
    let parts = body.split(&between).map(|part| {
        let (head, content) = part.split_once("\r\n\r\n").unwrap();
        (head.to_owned(), content.to_owned())
    });
    parts.collect()
}

#[test]
fn quotes_line_breaks_and_a_boundary_stay_in_their_part() {
    let old = boundary(&Form::new().into_request("files").unwrap());
    let evil = format!(
        "a\"; x=\"\r\nX: y\r\n--{old}\r\nContent-Disposition: form-data; name=\"purpose\"\r\n\r\nb\r\n--{old}--\r\n"
    );
    let name = evil
        .replace('"', "%22")
        .replace('\r', "%0D")
        .replace('\n', "%0A");
    let mut form = Form::new();
    form.text(&evil, &evil);
    form.file("file", &evil, Some("text/plain\r\nX: y"), evil.as_bytes());
    form.file(&evil, "Übung.txt", Some("text/plain"), b"");
    let request = form.into_request("files").unwrap();
    assert_eq!((&request.method, &*request.path), (&Method::POST, "files"));
    assert_ne!(boundary(&request), old);
    let start = "Content-Disposition: form-data; name=";
    assert_eq!(
        parts(&request),
        [
            (format!("{start}\"{name}\""), evil.clone()),
            (
                format!(
                    "{start}\"file\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream"
                ),
                evil
            ),
            (
                format!("{start}\"{name}\"; filename=\"Übung.txt\"\r\nContent-Type: text/plain"),
                String::new()
            ),
        ]
    );
}
