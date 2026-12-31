//! A small HTTP server on this machine, for the tests of a real client.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};

/// One request that came in.
#[derive(Clone, Debug)]
pub struct Got {
    /// For example `GET /path?query HTTP/1.1`.
    pub line: String,
    /// The headers with their names in lower case.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Got {
    pub fn header(&self, name: &str) -> Option<&str> {
        let mut found = self.headers.iter().filter(|(one, _)| one == name);
        found.next().map(|(_, value)| value.as_str())
    }

    pub fn path(&self) -> &str {
        self.line.split(' ').nth(1).unwrap()
    }
}

/// The head of an answer without its length, and the body.
pub struct Reply(pub String, pub Vec<u8>);

impl Reply {
    pub fn new(status: u16, headers: &[(&str, &str)], body: impl Into<Vec<u8>>) -> Self {
        let mut head = format!("HTTP/1.1 {status} Test\r\n");
        for (name, value) in headers {
            head = head + name + ": " + value + "\r\n";
        }
        Self(head, body.into())
    }
}

type Rule = dyn Fn(&Got) -> Option<Reply> + Send + Sync;

/// A clone is the same server.
#[derive(Clone)]
pub struct Site {
    pub url: String,
    rule: Arc<Rule>,
    got: Arc<Mutex<Vec<Got>>>,
    open: Arc<AtomicUsize>,
}

impl Site {
    /// A server with this rule. Without a reply it stays silent.
    pub async fn start(rule: impl Fn(&Got) -> Option<Reply> + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let site = Self {
            url: format!("http://{}", listener.local_addr().unwrap()),
            rule: Arc::new(rule),
            got: Arc::default(),
            open: Arc::default(),
        };
        let server = site.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let server = server.clone();
                server.open.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    // An error is a client that is gone.
                    drop(server.serve(stream).await);
                    server.open.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        site
    }

    pub fn got(&self) -> Vec<Got> {
        self.got.lock().unwrap().clone()
    }

    /// The paths of all requests.
    pub fn paths(&self) -> Vec<String> {
        self.got().iter().map(|got| got.path().to_owned()).collect()
    }

    /// Waits until no connection is open.
    pub async fn is_left(&self) {
        while self.open.load(Ordering::SeqCst) > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    async fn serve(&self, stream: TcpStream) -> std::io::Result<()> {
        let mut stream = BufReader::new(stream);
        while let Some(got) = read(&mut stream).await? {
            let reply = (self.rule)(&got);
            self.got.lock().unwrap().push(got);
            let Some(Reply(head, body)) = reply else {
                // Silent until the client goes.
                stream.read_u8().await?;
                return Ok(());
            };
            let length = body.len();
            stream.write_all(head.as_bytes()).await?;
            let end = format!("content-length: {length}\r\n\r\n");
            stream.write_all(end.as_bytes()).await?;
            stream.write_all(&body).await?;
        }
        Ok(())
    }
}

async fn read(stream: &mut BufReader<TcpStream>) -> std::io::Result<Option<Got>> {
    let mut line = String::new();
    if stream.read_line(&mut line).await? == 0 {
        return Ok(None);
    }
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        stream.read_line(&mut header).await?;
        let Some((name, value)) = header.trim_end().split_once(':') else {
            break;
        };
        headers.push((name.to_ascii_lowercase(), value.trim().to_owned()));
    }
    let mut got = Got {
        line: line.trim_end().to_owned(),
        headers,
        body: Vec::new(),
    };
    let length = got.header("content-length").unwrap_or("0").parse();
    got.body = vec![0; length.unwrap()];
    stream.read_exact(&mut got.body).await?;
    Ok(Some(got))
}
