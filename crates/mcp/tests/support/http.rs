//! A small HTTP server on this computer.

use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

#[derive(Debug, Clone, Default)]
pub struct Request {
    pub method: String,
    pub path: String,
    /// Names in small letters.
    pub headers: Vec<(String, String)>,
    pub body: Value,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        let found = self.headers.iter().find(|(key, _)| key == name);
        found.map(|(_, value)| value.as_str())
    }

    /// The method of the protocol.
    pub fn rpc(&self) -> &str {
        self.body["method"].as_str().unwrap_or_default()
    }

    /// The answer with this result.
    pub fn result(&self, result: Value) -> Response {
        Response::json(json!({"jsonrpc": "2.0", "id": self.body["id"], "result": result}))
    }

    pub fn error(&self, code: i64, message: &str) -> Response {
        let error = json!({"code": code, "message": message});
        Response::json(json!({"jsonrpc": "2.0", "id": self.body["id"], "error": error}))
    }
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Response {
    pub fn status(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: String::new(),
        }
    }

    pub fn json(body: Value) -> Self {
        let mut response = Self::status(200).with("content-type", "application/json");
        response.body = body.to_string();
        response
    }

    pub fn with(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
}

type Handler = Arc<dyn Fn(Request) -> BoxFuture<'static, Response> + Send + Sync>;

/// A server that ends with this value.
pub struct HttpServer {
    pub port: u16,
    seen: Arc<Mutex<Vec<Request>>>,
    task: JoinHandle<()>,
}

impl Drop for HttpServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl HttpServer {
    pub async fn start(answer: impl Fn(&Request) -> Response + Send + Sync + 'static) -> Self {
        Self::start_async(move |request| {
            let response = answer(&request);
            async move { response }
        })
        .await
    }

    pub async fn start_async<B>(answer: impl Fn(Request) -> B + Send + Sync + 'static) -> Self
    where
        B: Future<Output = Response> + Send + 'static,
    {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let handler: Handler = Arc::new(move |request| Box::pin(answer(request)));
        let notes = Arc::clone(&seen);
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, Arc::clone(&handler), Arc::clone(&notes)));
            }
        });
        Self { port, seen, task }
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }

    pub fn seen(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }

    /// The requests with a method of the protocol.
    pub fn calls(&self, method: &str) -> Vec<Request> {
        let seen = self.seen().into_iter();
        seen.filter(|request| request.rpc() == method).collect()
    }
}

async fn serve(stream: TcpStream, answer: Handler, seen: Arc<Mutex<Vec<Request>>>) {
    let mut stream = BufReader::new(stream);
    while let Some(request) = read(&mut stream).await {
        seen.lock().unwrap().push(request.clone());
        let response = answer(request).await;
        let mut head = format!("HTTP/1.1 {} Status\r\n", response.status);
        for (name, value) in &response.headers {
            write!(head, "{name}: {value}\r\n").unwrap();
        }
        write!(head, "content-length: {}\r\n\r\n", response.body.len()).unwrap();
        let bytes = [head.as_bytes(), response.body.as_bytes()].concat();
        if stream.write_all(&bytes).await.is_err() {
            return;
        }
    }
}

async fn read(stream: &mut BufReader<TcpStream>) -> Option<Request> {
    let mut line = String::new();
    if stream.read_line(&mut line).await.ok()? == 0 {
        return None;
    }
    let mut words = line.split_whitespace();
    let mut request = Request {
        method: words.next()?.into(),
        path: words.next()?.into(),
        ..Request::default()
    };
    loop {
        line.clear();
        stream.read_line(&mut line).await.ok()?;
        let Some((name, value)) = line.trim().split_once(':') else {
            break;
        };
        let entry = (name.to_ascii_lowercase(), value.trim().to_owned());
        request.headers.push(entry);
    }
    let length = request.header("content-length").unwrap_or("0");
    let mut body = vec![0; length.parse().ok()?];
    stream.read_exact(&mut body).await.ok()?;
    request.body = match serde_json::from_slice(&body) {
        Ok(body) => body,
        Err(_) if body.is_empty() => Value::Null,
        // For example a form.
        Err(_) => String::from_utf8_lossy(&body).into(),
    };
    Some(request)
}

/// Answers the first requests of a client with the old protocol. `None`: it is another request.
pub fn legacy_start(request: &Request) -> Option<Response> {
    let result = match request.rpc() {
        "server/discover" => return Some(request.error(-32601, "Method not found")),
        "initialize" => json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "test", "version": "1"},
        }),
        "ping" => json!({}),
        _ if request.method == "GET" => return Some(Response::status(405)),
        _ if request.method == "DELETE" => return Some(Response::status(200)),
        method if method.starts_with("notifications/") => return Some(Response::status(202)),
        _ => return None,
    };
    Some(request.result(result))
}

/// Starts a server that speaks one protocol. `answer` gives the results of all methods after the start of the connection.
pub async fn speak(
    is_legacy: bool,
    capabilities: Value,
    answer: impl Fn(&Request) -> Value + Send + Sync + 'static,
) -> HttpServer {
    HttpServer::start(move |request| {
        if is_legacy {
            let mut start = legacy_start(request);
            if let Some(response) = &mut start
                && request.rpc() == "initialize"
            {
                *response = request.result(json!({
                    "protocolVersion": "2025-11-25",
                    "capabilities": capabilities,
                    "serverInfo": {"name": "test", "version": "1"},
                }));
            }
            return start.unwrap_or_else(|| request.result(answer(request)));
        }
        if request.rpc() == "server/discover" {
            return request.result(json!({
                "resultType": "complete",
                "supportedVersions": ["2026-07-28"],
                "capabilities": capabilities,
                "ttlMs": 0,
                "cacheScope": "private",
            }));
        }
        let mut result = answer(request);
        if result.get("resultType").is_none() {
            result["resultType"] = "complete".into();
        }
        request.result(result)
    })
    .await
}
