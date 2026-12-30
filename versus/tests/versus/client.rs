//! A very small HTTP client.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use serde_json::Value;

/// Sends a request and returns the open connection.
pub(crate) fn send(
    url: &str,
    path: &str,
    headers: &BTreeMap<String, String>,
    body: &Value,
) -> TcpStream {
    let mut connection = TcpStream::connect(url.trim_start_matches("http://")).unwrap();
    connection
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let body = body.to_string();
    let mut request = format!("POST {path} HTTP/1.1\r\ncontent-length: {}\r\n", body.len());
    for (name, value) in headers {
        request.extend([name, ": ", value, "\r\n"]);
    }
    request.extend(["\r\n", &body]);
    connection.write_all(request.as_bytes()).unwrap();
    connection
}

/// Reads until the server closes the connection. Returns the status and everything behind the headers.
pub(crate) fn read(mut connection: TcpStream) -> (u16, String) {
    let mut answer = String::new();
    connection.read_to_string(&mut answer).unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, body.to_owned())
}

/// Leaves when the answer starts. Before that, the server may not know the request yet.
pub(crate) fn leave(mut connection: TcpStream) {
    connection.read_exact(&mut [0]).unwrap();
}

/// Starts a turn.
pub(crate) fn begin_turn(url: &str, turn: usize) {
    let path = format!("/versus/turn/{turn}");
    let (status, _) = read(send(url, &path, &BTreeMap::new(), &Value::Null));
    assert_eq!(status, 200);
}

/// The events of a stream in their order.
pub(crate) fn events(body: &str) -> Vec<Value> {
    body.lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .map(|event| serde_json::from_str(event).unwrap())
        .collect()
}
