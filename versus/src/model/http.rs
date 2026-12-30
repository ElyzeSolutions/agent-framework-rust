//! The small part of HTTP/1.1 that a model client needs. Own code can break a connection at an exact place.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Error, ErrorKind, Read, Result, Write};
use std::net::{Shutdown, TcpStream};

use serde_json::Value;

/// A request that arrived.
#[derive(Debug)]
pub(super) struct Request {
    pub(super) method: String,
    pub(super) path: String,
    /// Names in lower case.
    pub(super) headers: BTreeMap<String, String>,
    pub(super) body: Value,
}

/// Reads one request. `None` means that the client opened a connection and sent nothing.
pub(super) fn read(connection: &mut TcpStream) -> Result<Option<Request>> {
    let mut reader = BufReader::new(connection);
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    let mut words = line.split_whitespace();
    let (Some(method), Some(path)) = (words.next(), words.next()) else {
        return Err(Error::new(ErrorKind::InvalidData, "no HTTP request line"));
    };
    let (method, path) = (method.to_owned(), path.to_owned());
    let mut headers = BTreeMap::new();
    loop {
        line.clear();
        reader.read_line(&mut line)?;
        let Some((name, value)) = line.split_once(':') else {
            break;
        };
        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
    }
    if headers.contains_key("transfer-encoding") {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "a request needs a content-length",
        ));
    }
    let length = headers
        .get("content-length")
        .and_then(|length| length.parse().ok())
        .unwrap_or(0);
    let mut body = Vec::new();
    reader.take(length).read_to_end(&mut body)?;
    let body = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body)?
    };
    Ok(Some(Request {
        method,
        path,
        headers,
        body,
    }))
}

/// Sends a whole answer and closes the connection.
pub(super) fn send(
    connection: &mut TcpStream,
    status: u16,
    headers: &[(String, String)],
    body: &Value,
) -> Result<()> {
    let body = body.to_string();
    write_head(
        connection,
        status,
        "application/json",
        headers,
        &content_length(&body),
    )?;
    connection.write_all(body.as_bytes())?;
    connection.flush()
}

/// Sends the first half of an answer and breaks the connection.
pub(super) fn send_half(
    connection: &mut TcpStream,
    status: u16,
    headers: &[(String, String)],
    body: &Value,
) -> Result<()> {
    let body = body.to_string();
    write_head(
        connection,
        status,
        "application/json",
        headers,
        &content_length(&body),
    )?;
    let half: Vec<u8> = body.bytes().take(body.len() / 2).collect();
    connection.write_all(&half)?;
    connection.shutdown(Shutdown::Both)
}

/// Waits for the client. `true` means that it closed the connection.
pub(super) fn client_closed(connection: &mut TcpStream) -> bool {
    let mut rest = [0_u8; 64];
    loop {
        match connection.read(&mut rest) {
            Ok(0) => return true,
            Ok(_) => {}
            Err(error) => {
                return !matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut);
            }
        }
    }
}

fn content_length(body: &str) -> (String, String) {
    ("content-length".to_owned(), body.len().to_string())
}

fn write_head(
    connection: &mut TcpStream,
    status: u16,
    content_type: &str,
    headers: &[(String, String)],
    length: &(String, String),
) -> Result<()> {
    let framing = ("connection".to_owned(), "close".to_owned());
    let kind = ("content-type".to_owned(), content_type.to_owned());
    let mut head = format!("HTTP/1.1 {status} {}\r\n", reason(status));
    for (name, value) in headers.iter().chain([&kind, &framing, length]) {
        head.extend([name, ": ", value, "\r\n"]);
    }
    head.push_str("\r\n");
    connection.write_all(head.as_bytes())
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

/// An answer that is a stream of server-sent events. Without [`EventStream::end`] the client sees a broken answer.
pub(super) struct EventStream(TcpStream);

impl EventStream {
    pub(super) fn start(connection: &mut TcpStream, headers: &[(String, String)]) -> Result<Self> {
        write_head(
            connection,
            200,
            "text/event-stream; charset=utf-8",
            headers,
            &("transfer-encoding".to_owned(), "chunked".to_owned()),
        )?;
        connection.try_clone().map(Self)
    }

    pub(super) fn send(&mut self, event: &Value) -> Result<()> {
        let kind = event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("message");
        let text = format!("event: {kind}\ndata: {event}\n\n");
        write!(self.0, "{:x}\r\n{text}\r\n", text.len())?;
        self.0.flush()
    }

    pub(super) fn end(mut self) -> Result<()> {
        self.0.write_all(b"0\r\n\r\n")?;
        self.0.flush()
    }
}
