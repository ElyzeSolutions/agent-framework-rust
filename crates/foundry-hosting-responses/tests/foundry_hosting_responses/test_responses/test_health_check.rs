use http::StatusCode;

use crate::support::{Caller, host, says};

#[tokio::test]
async fn test_readiness() {
    let caller = Caller::local(host(&says("hi")));
    let reply = caller.get("/readiness").await;
    assert_eq!(reply.status, StatusCode::OK);
}
