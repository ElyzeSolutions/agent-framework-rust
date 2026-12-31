use std::io::Read as _;

use agent_framework_devui::DevUi;
use axum::body::{Body, to_bytes};
use bytes::Bytes;
use flate2::read::GzDecoder;
use tower_service::Service as _;

use crate::site::{Site, request};

/// The first page: its encoding, the length that the answer names, and its bytes.
async fn page(accepted: Option<&str>) -> (Option<String>, Bytes) {
    let mut asked = request("GET", "/devui/");
    if let Some(accepted) = accepted {
        asked = asked.header("accept-encoding", accepted);
    }
    let mut router = Site::new(DevUi::new()).router();
    let answer = router.call(asked.body(Body::empty()).unwrap()).await;
    let (parts, body) = answer.unwrap().into_parts();
    assert_eq!(parts.status, 200);
    let encoding = parts.headers.get("content-encoding");
    let encoding = encoding.map(|value| value.to_str().unwrap().to_owned());
    let bytes = to_bytes(body, usize::MAX).await.unwrap();
    if let Some(length) = parts.headers.get("content-length") {
        assert_eq!(length.to_str().unwrap(), bytes.len().to_string());
    }
    (encoding, bytes)
}

#[tokio::test]
async fn handle_request_async_negotiates_compression_and_preserves_content_async() {
    let (encoding, plain) = page(None).await;
    assert_eq!(encoding, None);
    assert!(!plain.is_empty());
    for accepted in ["br, identity", "gzip;q=0, br"] {
        assert_eq!(page(Some(accepted)).await, (None, plain.clone()));
    }
    for accepted in ["gzip", "br, GZIP;q=0.5"] {
        let (encoding, small) = page(Some(accepted)).await;
        assert_eq!(encoding.as_deref(), Some("gzip"), "{accepted}");
        assert!(small.len() < plain.len());
        let mut decoded = Vec::new();
        let mut decoder = GzDecoder::new(small.as_ref());
        decoder.read_to_end(&mut decoded).unwrap();
        assert_eq!(decoded, plain);
    }
}
