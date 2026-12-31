//! A whole server on a port, for its end.

use std::net::SocketAddr;

use agent_framework_core::StopToken;
use agent_framework_core::types::Result;
use agent_framework_foundry_hosting::{FoundryServer, HostConfig, Protocol};
use agent_framework_testkit::in_time;
use serde_json::Value;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use super::envelope;

pub(crate) struct Site {
    address: SocketAddr,
    stop: StopToken,
    pub(crate) serving: JoinHandle<Result<()>>,
}

impl Site {
    pub(crate) async fn start(host: impl Protocol, config: HostConfig) -> Self {
        let server = FoundryServer::from(config).with(host).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let stop = StopToken::new();
        let serving = {
            let stop = stop.clone();
            tokio::spawn(async move { server.serve(listener, &stop).await })
        };
        Self {
            address,
            stop,
            serving,
        }
    }

    pub(crate) async fn result(&self, method: &str, params: &Value) -> Value {
        let body = envelope(method, params);
        let head = "POST /a2a HTTP/1.1\r\nhost: test\r\na2a-version: 1.0\r\nconnection: close\r\n";
        let kind = "content-type: application/json\r\n";
        let request = format!("{head}{kind}content-length: {}\r\n\r\n{body}", body.len());
        let mut caller = TcpStream::connect(self.address).await.unwrap();
        caller.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        in_time(caller.read_to_string(&mut answer)).await.unwrap();
        let (_, body) = answer.split_once("\r\n\r\n").unwrap();
        let mut body: Value = serde_json::from_str(body).unwrap();
        body["result"].take()
    }

    pub(crate) fn end(&self) {
        self.stop.stop("the container ends");
    }
}
