use std::sync::Arc;

use agent_framework_declarative::{DefaultHttpRequestHandler, HttpRequestResult, WorkflowFactory};
use serde_json::json;

use crate::support::flow::Flow;
use crate::support::http::{Stub, Web, pairs};
use crate::support::site::{Reply, Site};

const FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/samples/workflows/http_request.yaml"
);

#[tokio::test]
async fn test_http_request_yaml_roundtrip() {
    let answer = r#"{"name": "runtime", "visibility": "public", "stars": 12345}"#;
    let answer = HttpRequestResult::new(200, answer)
        .header("content-type", "application/json")
        .header("x-ratelimit-remaining", "59");
    let stub = Stub::new(answer);
    let factory = WorkflowFactory::new().http_request_handler(stub.clone());
    let flow = Flow::from(factory.workflow_from_file(FILE).await.unwrap());
    let ran = flow.run(json!({})).await;
    assert_eq!(ran.get("Local.RepoOwner"), "dotnet");
    assert_eq!(
        ran.get("Local.RepoInfo"),
        &json!({"name": "runtime", "visibility": "public", "stars": 12345})
    );
    assert_eq!(
        ran.get("Local.RepoHeaders"),
        &json!({"content-type": "application/json", "x-ratelimit-remaining": "59"})
    );
    let sent = stub.one();
    assert_eq!(sent.method, "GET");
    assert_eq!(sent.url, "https://api.github.com/repos/dotnet/runtime");
    assert_eq!(
        sent.headers,
        pairs(&[
            ("Accept", "application/vnd.github+json"),
            ("User-Agent", "agent-framework-integration-test"),
        ])
    );
}

#[tokio::test]
async fn test_http_request_yaml_shared_handler_does_not_replay_cookies() {
    let cookie = [("Set-Cookie", "session=first; Path=/; HttpOnly")];
    let site = Site::start(move |_| Some(Reply::new(200, &cookie, "ok"))).await;
    let handler = Arc::new(DefaultHttpRequestHandler::to([&site.url]).unwrap());
    let factory = WorkflowFactory::new().shared_http_request_handler(handler);
    for caller in ["caller-a", "caller-b"] {
        let yaml = format!(
            "
kind: Workflow
trigger:
  kind: OnConversationStart
  id: http_cookie_test
  actions:
    - kind: HttpRequestAction
      id: request
      method: GET
      url: {}/x
      headers:
        Authorization: {caller}
      response: Local.Response
",
            site.url
        );
        let flow = Flow::from(factory.workflow_from_yaml(&yaml).unwrap());
        let ran = flow.run(json!({})).await;
        assert_eq!(ran.get("Local.Response"), "ok");
    }
    let got = site.got();
    let callers: Vec<_> = got.iter().map(|got| got.header("authorization")).collect();
    assert_eq!(callers, [Some("caller-a"), Some("caller-b")]);
    assert!(got.iter().all(|got| got.header("cookie").is_none()));
}

#[tokio::test]
async fn test_http_request_yaml_provider_receives_canonical_input_url() {
    let yaml = r#"
kind: Workflow
trigger:
  kind: OnConversationStart
  id: canonical_url_test
  actions:
    - kind: HttpRequestAction
      id: request
      method: GET
      url: '=Concatenate("https://api.example.test/", inputs.path)'
      queryParameters:
        term: =inputs.term
      response: Local.Response
"#;
    let web = Web::ok();
    let factory = WorkflowFactory::new().http_request_handler(web.handler());
    let flow = Flow::from(factory.workflow_from_yaml(yaml).unwrap());
    flow.run(json!({"path": "items/../settings?keep=a%20b", "term": "c d"}))
        .await;
    let expected = "https://api.example.test/settings?keep=a%20b&term=c%20d";
    assert_eq!(web.one().uri().to_string(), expected);
}

#[tokio::test]
async fn test_http_request_yaml_missing_handler_fails_at_build_time() {
    let workflow = WorkflowFactory::new().workflow_from_file(FILE).await;
    let error = workflow.unwrap_err().to_string();
    assert!(error.contains("HttpRequestAction"), "{error}");
    assert!(error.contains("http_request_handler"), "{error}");
}
