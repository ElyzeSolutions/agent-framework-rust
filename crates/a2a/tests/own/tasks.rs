//! Tasks over HTTP.

use agent_framework_a2a::protocol::*;
use agent_framework_a2a::{A2AExecutor, A2ARequest, A2AServer, Answers};
use serde_json::{Value, json};

use crate::fake_agent::{FakeAgent, part};
use crate::site::{Site, card, text, with};

async fn site(agent: &FakeAgent) -> Site {
    let executor = A2AExecutor::builder(agent.clone()).build().unwrap();
    Site::of(&A2AServer::builder(executor).build()).await
}

#[tokio::test]
async fn a_whole_answer_is_a_completed_task() {
    let site = site(&FakeAgent::saying("Paris")).await;
    let result = site.result("", "SendMessage", &text("Capital?")).await;
    let task = &result["task"];
    assert_eq!(task["status"]["state"], "TASK_STATE_COMPLETED");
    assert_eq!(task["artifacts"][0]["parts"][0]["text"], "Paris");
    let same = site.result("", "GetTask", &json!({"id": task["id"]})).await;
    assert_eq!(same["artifacts"], task["artifacts"]);
}

/// An agent can give its answer without any update.
#[tokio::test]
async fn an_answer_without_updates_is_in_the_stream_too() {
    let site = site(&FakeAgent::saying("Paris")).await;
    let answered = site
        .call("", "SendStreamingMessage", &text("Capital?"))
        .await;
    assert!(answered.text.contains("Paris"), "{}", answered.text);
}

/// The names of the events, and the texts of the results.
fn seen(events: &[Value]) -> Vec<String> {
    let name = |event: &Value| {
        let state = event.pointer("/statusUpdate/status/state");
        let text = event.pointer("/artifactUpdate/artifact/parts/0/text");
        let state = state.or_else(|| event.pointer("/task/status/state"));
        state.or(text).unwrap().as_str().unwrap().to_owned()
    };
    events.iter().map(name).collect()
}

#[tokio::test]
async fn a_streamed_answer_grows() {
    let agent = FakeAgent::streaming(vec![part(Some("a"), "Par"), part(Some("a"), "is")]);
    let site = site(&agent).await;
    let answered = site
        .call("", "SendStreamingMessage", &text("Capital?"))
        .await;
    assert_eq!(answered.kind, "text/event-stream");
    let events: Vec<_> = answered
        .events()
        .iter()
        .map(|one| one["result"].clone())
        .collect();
    let events = seen(&events);
    assert_eq!(events.last().unwrap(), "TASK_STATE_COMPLETED");
    let texts: Vec<_> = events
        .iter()
        .filter(|one| !one.starts_with("TASK"))
        .collect();
    assert_eq!(texts, ["Par", "is"]);
}

/// A caller that does not wait looks at the task later. So the task grows while the agent works.
#[tokio::test]
async fn a_caller_that_does_not_wait_gets_a_growing_task() {
    use agent_framework_core::Delivery;
    let agent = FakeAgent::saying("Paris");
    let site = site(&agent).await;
    let params = with(
        text("Capital?"),
        "/configuration",
        json!({"returnImmediately": true}),
    );
    let result = site.result("", "SendMessage", &params).await;
    assert!(result["task"]["id"].is_string());
    let work = async {
        while agent.requests().is_empty() {
            tokio::task::yield_now().await;
        }
    };
    crate::remote::in_time(work).await;
    assert_eq!(agent.requests()[0].delivery, Delivery::Streamed);
}

#[tokio::test]
async fn the_binding_http_json_works_too() {
    let site = site(&FakeAgent::saying("Paris")).await;
    let answered = site.ask("", "/message:send", Some(&text("Capital?"))).await;
    assert_eq!(answered.status, 200);
    let task = &answered.json()["task"];
    let path = format!("/tasks/{}", task["id"].as_str().unwrap());
    let same = site.ask("", &path, None).await.json();
    assert_eq!(same["status"]["state"], "TASK_STATE_COMPLETED");
}

/// No header or metadata of a caller can change how the server runs the agent.
#[tokio::test]
async fn a_run_knows_its_request() {
    let agent = FakeAgent::saying("Hi");
    let site = site(&agent).await;
    let params = with(text("Hello"), "/metadata", json!({"secret": "PRIVATE"}));
    let params = with(params, "/configuration", json!({"historyLength": 3}));
    let task = site.result("", "SendMessage", &params).await["task"].take();
    let request = &agent.requests()[0];
    let known = request.values.get::<A2ARequest>().unwrap();
    assert_eq!(known.task_id.as_deref(), task["id"].as_str());
    assert_eq!(known.context_id, task["contextId"].as_str().unwrap());
    assert_eq!(known.metadata["secret"], "PRIVATE");
    let configuration = known.configuration.as_ref().unwrap();
    assert_eq!(configuration.history_length, Some(3));
    assert!(!format!("{known:?}").contains("PRIVATE"));
}

#[tokio::test]
async fn the_card_is_public_when_there_is_one() {
    let executor = || {
        let agent = FakeAgent::saying("Hi");
        A2AExecutor::builder(agent).build().unwrap()
    };
    let path = "/.well-known/agent-card.json";
    let without = Site::of(&A2AServer::builder(executor()).build()).await;
    assert_eq!(without.ask("", path, None).await.status, 404);
    let builder = A2AServer::builder(executor()).card(card(AgentCapabilities::default()));
    let with_card = Site::of(&builder.build()).await;
    let shown = with_card.ask("", path, None).await.json();
    assert_eq!(shown["name"], "Guide");
}

/// Two agents live in one program, each at its own path.
#[tokio::test]
async fn a_router_fits_into_another_one() {
    let router = |answer: &str| {
        let executor = A2AExecutor::builder(FakeAgent::saying(answer))
            .build()
            .unwrap();
        A2AServer::builder(executor)
            .answers(Answers::Messages)
            .build()
            .router()
    };
    let both = axum::Router::new()
        .nest("/one", router("1"))
        .nest("/two", router("2"));
    let site = Site::start(both).await;
    for (path, answer) in [("/one", "1"), ("/two", "2")] {
        let path = format!("{path}/message:send");
        let answered = site.ask("", &path, Some(&text("Who?"))).await.json();
        assert_eq!(answered["message"]["parts"][0]["text"], answer);
    }
}

#[tokio::test]
async fn push_messages_and_the_long_card_are_refused() {
    let site = site(&FakeAgent::saying("Hi")).await;
    let config = json!({"taskId": "t", "id": "c", "url": "https://example.com"});
    let (code, _) = site
        .error("", "CreateTaskPushNotificationConfig", &config)
        .await;
    assert_eq!(code, i64::from(error_code::PUSH_NOTIFICATION_NOT_SUPPORTED));
    let (code, _) = site.error("", "GetExtendedAgentCard", &json!({})).await;
    assert_eq!(code, i64::from(error_code::UNSUPPORTED_OPERATION));
}

#[tokio::test]
async fn a_message_with_a_part_that_nobody_can_read_fails_only_its_task() {
    let agent = FakeAgent::saying("Hi");
    let site = site(&agent).await;
    let bad = crate::site::parts(&json!([{"url": "not a url"}]));
    let answered = site.call("", "SendMessage", &bad).await.json();
    let state = answered.pointer("/result/task/status/state");
    assert_eq!(state, Some(&json!("TASK_STATE_FAILED")), "{answered}");
    assert_eq!(agent.requests().len(), 0);
}
