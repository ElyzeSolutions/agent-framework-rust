//! Which results of approved calls go to the screen.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{AgUiAgent, ApprovalOwner, ApprovalStatus, RunContext};
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{
    MiddlewareSet, Tool, ToolCall, ToolContext, ToolError, Values, from_fn,
};
use agent_framework_testkit::{FakeClient, failing_tool, in_time, tool};
use futures_util::StreamExt as _;

use crate::support::*;

fn done() -> FakeClient {
    FakeClient::new([says("Done.")])
}

fn weather() -> Tool {
    let sunny = |values: &JsonMap| format!("Sunny in {}", text(&values["city"]));
    tool("get_weather", &["city"], move |values| sunny(values)).needs_approval()
}

const SEATTLE: Asked<'_> = Asked::new("call-seattle", "get_weather").with(r#"{"city":"Seattle"}"#);
const PORTLAND: Asked<'_> =
    Asked::new("call-portland", "get_weather").with(r#"{"city":"Portland"}"#);

/// The id and the text of each result on the screen.
fn results(events: &Value) -> Vec<(String, String)> {
    let results = of_type(events, "TOOL_CALL_RESULT");
    let result = |event: &Value| (text(&event["toolCallId"]), text(&event["content"]));
    items(&results).map(result).collect()
}

fn one(call_id: &str, content: &str) -> Vec<(String, String)> {
    vec![(call_id.to_owned(), content.to_owned())]
}

#[tokio::test]
async fn test_approved_call_emits_one_live_result_under_original_identity() {
    let weather = weather();
    let events = approve(&screen(&done(), &weather), &[SEATTLE]).await;
    assert_eq!(weather.call_count(), 1);
    assert_eq!(results(&events), one("call-seattle", "Sunny in Seattle"));
}

/// A Rust agent has no default values of its own, so the ones of the run are all.
#[tokio::test]
async fn test_approved_call_merges_function_invocation_kwargs_with_agent_defaults() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let inspect = move |_: JsonMap, context: ToolContext| {
        let value = |name| context.values.json(name).cloned();
        let seen = (value("runtime_only"), value("shared"));
        log.lock().unwrap().push((seen, context.session.is_some()));
        std::future::ready("inspected")
    };
    let tool = Tool::with_schema("inspect_context", "", json!({"type": "object"}), inspect);
    let values = Values::new()
        .with_json("runtime_only", "runtime")
        .with_json("shared", "runtime");
    let events = decide_all(
        &screen(&done(), &tool),
        &[(Asked::new("call-custom", "inspect_context"), true)],
        RunContext::new().values(values),
    )
    .await;
    let runtime = Some(json!("runtime"));
    assert_eq!(*seen.lock().unwrap(), [((runtime.clone(), runtime), true)]);
    assert_eq!(results(&events), one("call-custom", "inspected"));
}

#[tokio::test]
async fn test_rejected_call_does_not_execute_or_emit_live_result() {
    let weather = weather();
    let agent = screen(&done(), &weather);
    let events = decide_all(&agent, &[(SEATTLE, false)], RunContext::new()).await;
    assert_eq!(weather.call_count(), 0);
    assert_eq!(results(&events), []);
}

#[tokio::test]
async fn test_mixed_batch_preserves_approved_result_identity_and_order() {
    let weather = weather();
    let agent = screen(&done(), &weather);
    let decisions = [(SEATTLE, true), (PORTLAND, false)];
    let events = decide_all(&agent, &decisions, RunContext::new()).await;
    assert_eq!(weather.call_count(), 1);
    assert_eq!(results(&events), one("call-seattle", "Sunny in Seattle"));
}

fn consents() -> Value {
    json!([
        consent("https://example.com/first"),
        consent("https://example.com/second"),
    ])
}

fn is_consent_result(events: &Value) {
    let results = results(events);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].0, "call-pause");
    assert!(results[0].1.contains("OAuth consent is required"));
    assert!(!results[0].1.contains("https://"));
    let links = custom(events, "oauth_consent_request");
    let links: Value = items(&links)
        .map(|event| event["value"]["consent_link"].clone())
        .collect();
    let expected = json!(["https://example.com/first", "https://example.com/second"]);
    assert_eq!(links, expected);
}

const PAUSE: Asked<'_> = Asked::new("call-pause", "request_input");

#[tokio::test]
async fn test_approval_follow_up_group_preserves_terminal_result_contract() {
    let agent = screen(&done(), asking_tool("request_input", &consents()));
    is_consent_result(&approve(&agent, &[PAUSE]).await);

    let agent = screen(
        &done(),
        asking_tool("request_input", &json!([more_input()])),
    );
    let events = approve(&agent, &[PAUSE]).await;
    assert_eq!(results(&events), []);
    let texts = each(&of_type(&events, "TEXT_MESSAGE_CONTENT"), "delta");
    assert!(has(&texts, "Please provide more input."), "{texts}");
}

#[tokio::test]
async fn test_in_run_approval_follow_up_settles_only_with_terminal_result() {
    let deferred = Asked {
        owner: ApprovalOwner::Deferred,
        ..PAUSE
    };
    let cases = [
        (consents(), PAUSE, true),
        (consents(), deferred, true),
        (json!([more_input()]), PAUSE, false),
        (json!([]), PAUSE, true),
    ];
    for (prompts, asked, settles) in cases {
        let client = done();
        let agent = screen(&client, asking_tool("request_input", &prompts));
        let events = approve(&agent, &[asked]).await;

        bookends(&events);
        assert_eq!(results(&events).len(), usize::from(settles), "{prompts}");
        let expected = if settles {
            ApprovalStatus::Settled
        } else {
            ApprovalStatus::Pending
        };
        assert_eq!(status_of(&agent, "call-pause"), expected, "{prompts}");
        if prompts == consents() {
            is_consent_result(&events);
            assert_eq!(client.calls(), 0);
        }
    }
}

#[tokio::test]
async fn test_in_run_oauth_consent_preserves_approved_sibling_result() {
    let weather = tool("get_weather", &[], |_| "Sunny".into());
    let prompts = json!([consent("https://example.com/consent")]);
    let tools = [asking_tool("request_consent", &prompts), weather.clone()];
    let agent = screen(&done(), tools);
    let asked = [
        Asked::new("call-consent", "request_consent"),
        Asked::new("call-weather", "get_weather"),
    ];
    let mut results = results(&approve(&agent, &asked).await);
    results.sort();

    assert_eq!(results.len(), 2);
    assert_eq!(results[0].0, "call-consent");
    assert_eq!(results[1..], one("call-weather", "Sunny"));
    assert_eq!(weather.call_count(), 1);
    for call_id in ["call-consent", "call-weather"] {
        assert_eq!(status_of(&agent, call_id), ApprovalStatus::Settled);
    }
}

#[tokio::test]
async fn test_in_run_pause_settles_with_result_from_outer_function_middleware() {
    let resolve = from_fn(|call: &mut ToolCall, next| {
        Box::pin(async move {
            match next.run(call).await {
                Err(ToolError::NeedsInput(_)) => {
                    call.output = Some(vec![Content::text("resolved by policy")]);
                    Ok(())
                }
                other => other,
            }
        })
    });
    let agent = ChatAgent::builder(done())
        .tools(asking_tool("request_input", &json!([more_input()])))
        .middleware(MiddlewareSet::new().with_tool(resolve));
    let agent = AgUiAgent::new(agent.build().unwrap());
    let events = approve(&agent, &[PAUSE]).await;
    assert_eq!(results(&events), one("call-pause", "resolved by policy"));
    assert_eq!(status_of(&agent, "call-pause"), ApprovalStatus::Settled);
}

#[tokio::test]
async fn test_in_run_pause_returns_to_pending_when_stream_closes_early() {
    let tool = asking_tool("request_input", &json!([more_input()]));
    let agent = screen(&done(), tool);
    let input = resume_input(&agent, &[(PAUSE, true)]);
    let mut stream = agent.run(run_input(&input), RunContext::new());
    in_time(async {
        while let Some(event) = stream.next().await {
            if as_json(event.unwrap())["type"] == "TEXT_MESSAGE_CONTENT" {
                return;
            }
        }
        panic!("no text");
    })
    .await;
    drop(stream);
    assert_eq!(status_of(&agent, "call-pause"), ApprovalStatus::Pending);
}

#[tokio::test]
async fn test_approval_execution_failure_emits_one_terminal_error_result() {
    let agent = screen(&done(), failing_tool("fail", "secret failure detail"));
    let events = approve(&agent, &[Asked::new("call-custom", "fail")]).await;
    let expected = one("call-custom", "Error: Function failed.");
    assert_eq!(results(&events), expected);
}

#[tokio::test]
async fn test_no_approval_path_emits_no_approval_specific_duplicate_result() {
    let input = in_run(
        "thread-ordinary",
        "run-ordinary",
        &user("Run it")["messages"],
    );
    let contents = [gave("call-ordinary", "ordinary result")];
    let events = play_stub(&contents, agent_framework_ag_ui::AgUiOptions::new(), &input).await;
    assert_eq!(results(&events), one("call-ordinary", "ordinary result"));
}
