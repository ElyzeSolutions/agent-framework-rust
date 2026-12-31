//! Which scope is for a content.

use agent_framework_core::types::Message;
use agent_framework_purview::model::Activity;
use agent_framework_purview::{
    PolicyCheck as _, PurviewFailure, PurviewLocationType, PurviewSettings,
};
use serde_json::{Value, json};

use crate::support::{
    ACTIVITIES, APPLICATION, Answers, Graph, PROCESS, URL, USER, person, scope, settings,
    settings_at, upload, warm,
};

fn block() -> Value {
    json!([{"action": "blockAccess"}])
}

fn for_activity(mut scope: Value, activity: &str) -> Value {
    scope["activities"] = json!(activity);
    scope
}

/// Asks two times, so the second question uses the scopes of the cache. Returns whether it is blocked and the mode of the request.
async fn ask(graph: &Graph, settings: PurviewSettings, activity: &Activity) -> (bool, bool) {
    let processor = graph.processor(&person(USER), settings);
    let message = Message::assistant("Synthetic response");
    let ask = || async {
        let messages = [&message];
        let verdict = processor.check(&messages, activity, None, None);
        let verdict = verdict.await.unwrap();
        processor.finish().await;
        verdict.is_blocked
    };
    ask().await;
    let is_blocked = ask().await;
    let requests = graph.requests(PROCESS);
    assert_eq!(requests.len(), 2);
    (is_blocked, requests[1].headers.contains_key("prefer"))
}

#[tokio::test]
async fn check_applicable_scopes_selects_scope_for_request_activity() {
    for (activity, name) in [
        (Activity::UPLOAD_FILE, "uploadFile"),
        (Activity::DOWNLOAD_FILE, "downloadFile"),
        (Activity::DOWNLOAD_TEXT, "downloadText"),
    ] {
        let of = |mode| scope(APPLICATION, "app-id", mode, &json!([]));
        let scopes = json!([
            for_activity(of("evaluateOffline"), "uploadText"),
            for_activity(of("evaluateInline"), name),
        ]);
        let graph = Graph::with_scopes(&scopes);
        let (_, is_inline) = ask(&graph, settings(), &activity).await;
        assert!(is_inline, "{name}");
    }
}

#[tokio::test]
async fn process_messages_async_matches_any_location_in_scope_when_matching_location_first_async() {
    let mut scope = scope(APPLICATION, "app-id", "evaluateInline", &block());
    let other = json!({"@odata.type": APPLICATION, "value": "other-app-456"});
    scope["locations"].as_array_mut().unwrap().push(other);
    let graph = Graph::with_scopes(&json!([scope]));
    let (is_blocked, _) = ask(&graph, settings(), &Activity::UPLOAD_TEXT).await;
    assert!(is_blocked);
    assert_eq!(graph.count(ACTIVITIES), 0);
}

#[tokio::test]
async fn process_messages_async_enforces_cached_location_policy_without_server_actions_async() {
    let domain = "microsoft.graph.policyLocationDomain";
    for (kind, own, given, name) in [
        (
            PurviewLocationType::Uri,
            "https://APP.example.invalid",
            "https://app.example.invalid",
            URL,
        ),
        (
            PurviewLocationType::Domain,
            "APP.example.invalid",
            "app.example.invalid",
            domain,
        ),
    ] {
        let scope = scope(name, given, "evaluateInline", &block());
        let graph = Graph::with_scopes(&json!([for_activity(scope, "downloadText")]));
        let settings = settings_at(kind, own);
        let decision = ask(&graph, settings, &Activity::DOWNLOAD_TEXT).await;
        assert_eq!(decision, (true, true), "{own}");
    }
}

/// Neither the settings nor the token say where the application is.
#[tokio::test]
async fn process_messages_async_with_unusable_app_location_does_not_submit_content_async() {
    let mut claims = person(USER);
    claims["appid"] = Value::Null;
    let graph = Graph::new(Answers::default());
    let processor = graph.processor(&claims, PurviewSettings::new("TestApp"));
    let error = upload(&processor, &[Message::user("Synthetic prompt")]).await;
    let error = error.unwrap_err();
    assert_eq!(PurviewFailure::of(&error), Some(PurviewFailure::Request));
    let text = "App location not provided or inferable";
    assert!(error.to_string().contains(text), "{error}");
    processor.finish().await;
    assert_eq!(graph.0.paths(), Vec::<String>::new());
}

#[tokio::test]
async fn process_messages_async_sends_content_activities_when_no_applicable_scopes_async() {
    let scope = scope(APPLICATION, "app-456", "evaluateInline", &block());
    let graph = Graph::with_scopes(&json!([scope]));
    let processor = graph.processor(&person(USER), settings());
    warm(&processor).await;
    let verdict = upload(&processor, &[Message::user("x")]).await.unwrap();
    processor.finish().await;
    assert!(!verdict.is_blocked);
    assert_eq!((graph.count(PROCESS), graph.count(ACTIVITIES)), (1, 2));
}
