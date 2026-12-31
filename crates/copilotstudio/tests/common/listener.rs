//! A server on this machine that reads one request after the other and always gives the same stream.

use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

/// The heads of the requests, in small letters.
pub type Heads = Arc<Mutex<Vec<String>>>;

/// Starts the server and gives its address. It ends with the runtime of the test.
pub async fn listen(answer: String) -> (String, Heads) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/agent", listener.local_addr().unwrap());
    let heads = Heads::default();
    let seen = Arc::clone(&heads);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut bytes = Vec::new();
            let end = loop {
                let mut part = [0; 4096];
                let count = socket.read(&mut part).await.unwrap();
                bytes.extend_from_slice(&part[..count]);
                let end = bytes.windows(4).position(|four| four == b"\r\n\r\n");
                if let Some(end) = end {
                    break end;
                }
                assert!(count > 0, "the request has no end");
            };
            let head = String::from_utf8_lossy(&bytes[..end]).to_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "));
            let length: usize = length.map_or(0, |length| length.parse().unwrap());
            let mut rest = vec![0; (end + 4 + length).saturating_sub(bytes.len())];
            socket.read_exact(&mut rest).await.unwrap();
            seen.lock().unwrap().push(head);
            let answer = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                answer.len()
            );
            socket.write_all(answer.as_bytes()).await.unwrap();
        }
    });
    (address, heads)
}
