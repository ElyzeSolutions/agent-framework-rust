//! The key goes to the server, and nowhere else.

use agent_framework_qdrant::{QdrantSettings, QdrantStore};
use agent_framework_types::JsonMap;
use agent_framework_vectors::Collection;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::support::definition;

/// Answers one request and gives its head.
async fn serve(listener: TcpListener) -> String {
    let (mut stream, _) = listener.accept().await.unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(stream.read_u8().await.unwrap());
    }
    let body = r#"{"result":{"exists":true}}"#;
    let answer = format!(
        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(answer.as_bytes()).await.unwrap();
    String::from_utf8(head).unwrap()
}

#[tokio::test]
async fn test_api_key_unwrapped_at_sdk_boundary() {
    for key in [None, Some("test-api-key"), Some("")] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let mut settings = QdrantSettings::new().url(format!("http://{address}"));
        if let Some(key) = key {
            settings = settings.api_key(key);
        }
        let store = QdrantStore::connect(&settings).unwrap();
        let table: Collection<JsonMap> = Collection::open(&store, "test", definition()).unwrap();
        let (exists, head) = tokio::join!(table.exists(), serve(listener));
        assert!(exists.unwrap());
        assert!(
            head.starts_with("GET /collections/test/exists HTTP/1.1"),
            "{head}"
        );
        let sent = head.lines().find_map(|line| line.strip_prefix("api-key:"));
        assert_eq!(sent.map(str::trim), key);
        assert!(!format!("{settings:?}{store:?}").contains("test-api-key"));
    }
}
