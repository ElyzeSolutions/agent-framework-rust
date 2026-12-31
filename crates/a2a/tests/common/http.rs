//! A small HTTP server on this machine. It keeps its connections open, as a real one does.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::Value;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};

/// What came in.
#[derive(Debug, Clone)]
pub struct Got {
    pub path: String,
    /// All lines of the head, in lower case.
    pub head: String,
    pub body: Value,
}

/// What goes out: the status, more lines for the head, and the body.
pub struct Reply(pub u16, pub String, pub String);

impl Reply {
    /// JSON.
    pub fn json(body: &Value) -> Self {
        let head = "content-type: application/json\r\n".to_owned();
        Self(200, head, body.to_string())
    }
}

/// A clone is the same server.
#[derive(Clone)]
pub struct Server {
    pub url: String,
    got: Arc<Mutex<Vec<Got>>>,
    connections: Arc<AtomicUsize>,
}

impl Server {
    /// Starts a server that answers with this rule.
    pub async fn start(rule: impl Fn(&Got) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = Self {
            url: format!("http://{}", listener.local_addr().unwrap()),
            got: Arc::default(),
            connections: Arc::default(),
        };
        let (state, rule) = (server.clone(), Arc::new(rule));
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (state, rule) = (state.clone(), Arc::clone(&rule));
                tokio::spawn(async move {
                    state.connections.fetch_add(1, Ordering::SeqCst);
                    state.serve(stream, &*rule).await;
                    state.connections.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        server
    }

    /// All requests so far.
    pub fn got(&self) -> Vec<Got> {
        self.got.lock().unwrap().clone()
    }

    /// How many connections are open.
    pub fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    async fn serve(&self, stream: TcpStream, rule: &(dyn Fn(&Got) -> Reply + Send + Sync)) {
        let mut stream = BufReader::new(stream);
        while let Some(got) = read(&mut stream).await {
            self.got.lock().unwrap().push(got.clone());
            let Reply(status, head, body) = rule(&got);
            let length = body.len();
            let answer =
                format!("HTTP/1.1 {status} Test\r\n{head}content-length: {length}\r\n\r\n{body}");
            if stream.write_all(answer.as_bytes()).await.is_err() {
                return;
            }
        }
    }
}

async fn read(stream: &mut BufReader<TcpStream>) -> Option<Got> {
    let mut head = String::new();
    while !head.ends_with("\r\n\r\n") {
        if stream.read_line(&mut head).await.ok()? == 0 {
            return None;
        }
    }
    let path = head.split_whitespace().nth(1)?.to_owned();
    let head = head.to_lowercase();
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .map_or(0, |length| length.trim().parse().unwrap());
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await.ok()?;
    let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
    Some(Got { path, head, body })
}
