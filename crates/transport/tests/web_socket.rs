//! A web socket against a small server on this machine.
#![cfg(test)]
#![cfg(feature = "websocket")]

use std::time::Duration;

use agent_framework_transport::{
    HttpTransport, Socket, SocketAnswer, SocketMessage, Transport, TransportErrorKind,
    TransportRequest,
};
use futures_util::{SinkExt, StreamExt};
use http::{HeaderMap, HeaderValue, Method, StatusCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::{Message, Utf8Bytes};

const LIMIT: Duration = Duration::from_secs(20);

async fn in_time<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(LIMIT, work)
        .await
        .expect("the test hangs")
}

/// Talks with one client. The server gives the path and the token of the request back.
async fn serve<W, B>(work: W) -> (HttpTransport, tokio::task::JoinHandle<(String, String)>)
where
    W: FnOnce(WebSocketStream<TcpStream>) -> B + Send + 'static,
    B: Future<Output = ()> + Send,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut seen = (String::new(), String::new());
        let look = |request: &Request, response: Response| {
            seen.0 = request.uri().to_string();
            let token = request.headers().get("authorization");
            seen.1.push_str(token.unwrap().to_str().unwrap());
            Ok(response)
        };
        let socket = tokio_tungstenite::accept_hdr_async(socket, look).await;
        work(socket.unwrap()).await;
        seen
    });
    let headers = HeaderMap::from_iter([(
        http::header::AUTHORIZATION,
        HeaderValue::from_static("Bearer secret"),
    )]);
    let transport = HttpTransport::new(&address).unwrap().with_headers(headers);
    (transport, server)
}

fn request() -> TransportRequest {
    TransportRequest::new(Method::GET, "realtime?model=m", "")
}

async fn open(transport: &HttpTransport) -> Socket {
    match in_time(transport.connect(request())).await.unwrap() {
        SocketAnswer::Open(socket) => socket,
        SocketAnswer::Refused(response) => panic!("{response:?}"),
    }
}

#[tokio::test]
async fn messages_go_in_both_directions_until_the_program_closes() {
    let (transport, server) = serve(|mut socket| async move {
        while let Some(Ok(message)) = socket.next().await {
            if message.is_text() || message.is_binary() {
                socket.send(Message::Ping(vec![1].into())).await.unwrap();
                socket.send(message).await.unwrap();
            }
        }
    })
    .await;
    let mut socket = open(&transport).await;
    let long = "ü".repeat(300_000);
    for message in [
        SocketMessage::Text("hello".to_owned()),
        SocketMessage::Text(long),
        SocketMessage::Binary(vec![1, 2].into()),
    ] {
        in_time(socket.writer.send(message.clone())).await.unwrap();
        let answer = in_time(socket.reader.next()).await.unwrap().unwrap();
        assert_eq!(answer, message);
    }
    in_time(socket.writer.close()).await.unwrap();
    assert!(in_time(socket.reader.next()).await.is_none());
    // A second end is no error.
    in_time(socket.writer.close()).await.unwrap();
    let (path, token) = in_time(server).await.unwrap();
    assert_eq!(path, "/v1/realtime?model=m");
    assert_eq!(token, "Bearer secret");
}

#[tokio::test]
async fn a_close_with_a_reason_is_an_error_without_the_text() {
    for (code, is_error) in [(CloseCode::Normal, false), (CloseCode::Error, true)] {
        let (transport, _server) = serve(move |mut socket| async move {
            let reason = Utf8Bytes::from_static("private-value");
            let frame = CloseFrame { code, reason };
            socket.close(Some(frame)).await.unwrap();
            while socket.next().await.is_some() {}
        })
        .await;
        let mut socket = open(&transport).await;
        let end = in_time(socket.reader.next()).await;
        assert_eq!(end.is_some(), is_error);
        if let Some(error) = end {
            let error = error.unwrap_err();
            assert_eq!(error.kind(), TransportErrorKind::Interrupted);
            assert!(error.to_string().contains("1011"), "{error}");
            assert!(!format!("{error:?}").contains("private-value"));
        }
        assert!(in_time(socket.reader.next()).await.is_none());
    }
}

#[tokio::test]
async fn a_connection_that_breaks_is_an_error() {
    let (transport, _server) = serve(|socket| async move { drop(socket) }).await;
    let mut socket = open(&transport).await;
    let error = in_time(socket.reader.next()).await.unwrap().unwrap_err();
    assert_eq!(error.kind(), TransportErrorKind::Interrupted);
}

/// Answers with a fixed text.
async fn plain(answer: &'static str) -> HttpTransport {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/v1", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buffer = [0; 4096];
        let _ = socket.read(&mut buffer).await.unwrap();
        socket.write_all(answer.as_bytes()).await.unwrap();
        // The client decides when it is over.
        let _ = socket.read(&mut buffer).await;
    });
    HttpTransport::new(&address).unwrap()
}

#[tokio::test]
async fn a_refusal_is_an_answer() {
    let head = "HTTP/1.1 401 Unauthorized\r\ncontent-length: 2\r\n\r\nno";
    let transport = plain(head).await;
    let answer = in_time(transport.connect(request())).await.unwrap();
    let SocketAnswer::Refused(answer) = answer else {
        panic!("the socket is open");
    };
    assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
    assert_eq!(answer.body.read(10).await.unwrap(), "no");
}

#[tokio::test]
async fn an_answer_that_does_not_know_the_key_is_an_error() {
    let head = "HTTP/1.1 101 Switching Protocols\r\nconnection: upgrade\r\nupgrade: websocket\r\nsec-websocket-accept: other\r\n\r\n";
    let transport = plain(head).await;
    let error = in_time(transport.connect(request())).await.unwrap_err();
    assert_eq!(error.kind(), TransportErrorKind::Connect);
}

#[tokio::test]
async fn a_silent_service_ends_the_wait() {
    let transport = plain("").await;
    let mut request = request();
    request.call.idle_timeout = Some(Duration::from_millis(50));
    let error = in_time(transport.connect(request)).await.unwrap_err();
    assert_eq!(error.kind(), TransportErrorKind::TimedOut);
}
