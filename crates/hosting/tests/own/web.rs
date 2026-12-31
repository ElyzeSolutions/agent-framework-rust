use std::time::Duration;

use agent_framework_core::StopToken;
use agent_framework_hosting::web::{OwnerRule, WebLimits, events, read_json};
use agent_framework_hosting::{Owner, Work, sse};
use agent_framework_testkit::in_time;
use axum::body::{Body, Bytes, to_bytes};
use axum::response::IntoResponse as _;
use futures_util::{StreamExt as _, stream};
use http::Request;
use serde_json::{Value, json};

#[test]
fn a_request_without_an_owner_is_refused() {
    let rule = OwnerRule::new(|request| {
        let name = request.headers.get("x-user")?.to_str().ok()?;
        Owner::new(name).ok()
    });
    let owner = |name: Option<&str>| {
        let mut request = Request::builder();
        if let Some(name) = name {
            request = request.header("x-user", name);
        }
        rule.owner(&request.body(()).unwrap().into_parts().0)
    };

    assert_eq!(owner(Some("ana")).unwrap().as_str(), "ana");
    assert_eq!(owner(Some("  ")).unwrap_err().status, 401);
    let error = owner(None).unwrap_err().into_response();
    assert_eq!(error.status(), 401);
}

#[tokio::test]
async fn a_body_has_a_limit() {
    let limits = WebLimits {
        body: 10,
        ..WebLimits::default()
    };
    let read = async |body: Body, length: Option<&str>| {
        let mut request = Request::builder();
        if let Some(length) = length {
            request = request.header("content-length", length);
        }
        let parts = request.body(()).unwrap().into_parts().0;
        read_json::<Value>(&parts, body, &limits).await
    };

    assert_eq!(
        read("[1,2,3,4]".into(), None).await.unwrap(),
        json!([1, 2, 3, 4])
    );
    // The server does not wait for a body that says that it is too large.
    let endless = Body::from_stream(stream::pending::<Result<Bytes, std::io::Error>>());
    let error = in_time(read(endless, Some("11"))).await.unwrap_err();
    assert_eq!(error.status, 413);
    // A body can also lie, or not say it.
    let parts = stream::repeat_with(|| Ok::<_, std::io::Error>(Bytes::from_static(b"[[[[")));
    let error = in_time(read(Body::from_stream(parts), Some("4"))).await;
    assert_eq!(error.unwrap_err().status, 413);
    let broken = stream::iter([Err::<Bytes, _>(std::io::Error::other("secret"))]);
    let error = read(Body::from_stream(broken), None).await.unwrap_err();
    assert_eq!(error.status, 400);
    assert!(!error.message.contains("secret"));
}

#[tokio::test]
async fn a_wrong_body_is_not_repeated_in_the_error() {
    let limits = WebLimits::default();
    let parts = Request::new(()).into_parts().0;
    for body in ["{\"password\": hunter2}", "\"hunter2\"", "", "\u{0}"] {
        let error = read_json::<Vec<u32>>(&parts, body.into(), &limits).await;
        let error = error.unwrap_err();
        assert_eq!(error.status, 400);
        assert!(!error.message.contains("hunter2"), "{error}");
    }
    let deep = "[".repeat(1_000_000);
    let error = read_json::<Value>(&parts, deep.into(), &limits).await;
    assert_eq!(error.unwrap_err().status, 400);
}

#[tokio::test(start_paused = true)]
async fn a_silent_stream_gets_a_comment() {
    let frames = stream::unfold(0, |at| async move {
        if at == 2 {
            return None;
        }
        tokio::time::sleep(Duration::from_secs(20)).await;
        Some((sse::event("tick", &json!({"at": at})).unwrap(), at + 1))
    });
    let response = events(frames, Duration::from_secs(15));

    let kind = response.headers()["content-type"].to_str().unwrap();
    assert!(kind.starts_with("text/event-stream"));
    let body = to_bytes(response.into_body(), 10_000).await.unwrap();
    let tick = |at: u32| format!(": still here\n\nevent: tick\ndata: {{\"at\":{at}}}\n\n");
    assert_eq!(body, format!("{}{}", tick(0), tick(1)));
}

#[tokio::test]
async fn a_closed_connection_stops_the_work() {
    let stop = StopToken::new();
    let of_work = stop.clone();
    let work = Work::start(stop.clone(), |out| async move {
        out.send("data: 1\n\n".to_owned()).await;
        of_work.stopped().await;
    });
    let frames = work.map(Result::unwrap_or_default);
    let response = events(frames, Duration::from_secs(15));

    let mut body = response.into_body().into_data_stream();
    assert_eq!(in_time(body.next()).await.unwrap().unwrap(), "data: 1\n\n");
    assert!(!stop.is_stopped());
    drop(body);
    assert!(stop.is_stopped());
}
