mod clients;
mod encodings;
mod limits;
mod queries;
mod requests;

use std::sync::{Arc, Mutex};

use agent_framework_core::types::Error;
use agent_framework_declarative::{
    DefaultHttpRequestHandler, HttpClient, HttpRequestHandler as _, HttpRequestInfo,
    HttpRequestResult,
};
use agent_framework_testkit::in_time;

const URL: &str = "https://api.example.test/items";

/// Sends a request that must have an answer.
async fn send(handler: &DefaultHttpRequestHandler, request: HttpRequestInfo) -> HttpRequestResult {
    in_time(handler.send(request)).await.unwrap()
}

/// Sends a request that must have none.
async fn fails(handler: &DefaultHttpRequestHandler, request: HttpRequestInfo) -> Error {
    let answer = in_time(handler.send(request)).await;
    answer.expect_err("the request must fail")
}

/// What a function that chooses a client saw.
type Seen = Arc<Mutex<Vec<HttpRequestInfo>>>;

/// A handler whose client comes from a function.
fn choosing(
    handler: DefaultHttpRequestHandler,
    client: Option<Arc<dyn HttpClient>>,
) -> (DefaultHttpRequestHandler, Seen) {
    let seen = Seen::default();
    let all = Arc::clone(&seen);
    let handler = handler.choose_client(move |request| {
        all.lock().unwrap().push(request);
        let client = client.clone();
        async move { Ok(client) }
    });
    (handler, seen)
}
