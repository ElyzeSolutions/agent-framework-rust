//! A turn asks a service again only when nothing happened before the refusal.

use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Content;
use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Error, ErrorKind, Result};
use agent_framework_durable::{TurnInfo, TurnListener};
use agent_framework_testkit::{FakeClient, Reply, tool, update};
use serde_json::json;

use crate::service::{
    Probe, builder, check_failed, coded, durable, host, missing_parent, refuse, request,
    saved_session, storing, turns,
};
use crate::state::map;
use crate::test_invocation_safety::call_lookup;

#[derive(Clone, Default)]
struct Heard(Arc<Mutex<Vec<String>>>);

impl TurnListener for Heard {
    fn update<'a>(
        &'a self,
        update: &'a AgentResponseUpdate,
        _: &'a TurnInfo,
    ) -> BoxFuture<'a, Result<()>> {
        self.0.lock().unwrap().push(format!(
            "update {} {}",
            update.text(),
            json!(update.additional_properties)
        ));
        Box::pin(std::future::ready(Ok(())))
    }

    fn answer<'a>(&'a self, _: &'a AgentResponse, _: &'a TurnInfo) -> BoxFuture<'a, Result<()>> {
        self.0.lock().unwrap().push("answer".to_owned());
        Box::pin(std::future::ready(Ok(())))
    }
}

#[tokio::test(start_paused = true)]
async fn test_started_stream_failure_preserves_metadata_without_retry() {
    let mut part = update(vec![Content::text("partial")]);
    part.additional_properties = Some(map(json!({"model_metadata": {"tags": ["keep"]}})));
    let text = "streamed response id was rejected after partial output";
    let client = storing(FakeClient::new([Reply::Broken(
        vec![part],
        missing_parent(text),
    )]));
    let probe = Probe::default();
    let heard = Heard::default();
    let agent = durable(builder(&client).provider(probe.clone()));
    let mut host = host(agent.with_listener(Arc::new(heard.clone())));
    let answer = host.run(request("stream-corr", &["B"])).await;
    check_failed(&host, "stream-corr", &answer, "ChatClient", text);
    assert_eq!(client.calls(), 1);
    assert_eq!(*probe.service_ids.lock().unwrap(), [Some(json!("S0"))]);
    let heard = heard.0.lock().unwrap();
    assert_eq!(
        *heard,
        [r#"update partial {"model_metadata":{"tags":["keep"]}}"#]
    );
    assert_eq!(saved_session(&host)["service_session_id"], "S0");
}

#[tokio::test(start_paused = true)]
async fn test_zero_output_failure_retries_identical_input_with_bound_and_saved_session() {
    let texts = ["attempt-1", "attempt-2", "attempt-3", "attempt-4"];
    let client = storing(FakeClient::new(texts.map(refuse)));
    let probe = Probe::default();
    let mut host = host(durable(builder(&client).provider(probe.clone())));
    let answer = host.run(request("retry-corr", &["ctx-1"])).await;
    check_failed(&host, "retry-corr", &answer, "ChatClient", "attempt-4");
    let calls = client.requests();
    assert_eq!(calls.len(), 4);
    let sent = |number: usize| {
        let messages = calls[number].messages.visible();
        messages.map(|message| json!(message)).collect::<Vec<_>>()
    };
    for number in 1..4 {
        assert_eq!(sent(number), sent(0));
    }
    assert_eq!(
        *probe.service_ids.lock().unwrap(),
        vec![Some(json!("S0")); 4]
    );
    assert_eq!(saved_session(&host)["service_session_id"], "S0");
}

#[tokio::test(start_paused = true)]
async fn test_unrelated_structured_error_code_does_not_retry() {
    let error = coded("different provider failure", "content_filter");
    let client = storing(FakeClient::new([Reply::Broken(Vec::new(), error)]));
    let mut host = host(durable(builder(&client)));
    let answer = host.run(request("unrelated-corr", &["B"])).await;
    check_failed(
        &host,
        "unrelated-corr",
        &answer,
        "ChatClient",
        "different provider failure",
    );
    assert_eq!(client.calls(), 1);
    assert_eq!(saved_session(&host)["service_session_id"], "S0");
}

#[tokio::test(start_paused = true)]
async fn test_wrapped_retry_cause_equal_to_the_original_missing_response_error_does_not_continue_retrying()
 {
    let first = missing_parent("first rejection");
    let second = Error::new(ErrorKind::Agent, "wrapped retry failure").with_source(first.clone());
    let replies = [first, second].map(|error| Reply::Broken(Vec::new(), error));
    let client = storing(FakeClient::new(replies));
    let mut host = host(durable(builder(&client)));
    let answer = host.run(request("wrapped-corr", &["B"])).await;
    check_failed(
        &host,
        "wrapped-corr",
        &answer,
        "Agent",
        "wrapped retry failure",
    );
    assert_eq!(client.calls(), 2);
}

#[tokio::test(start_paused = true)]
async fn test_tool_progress_blocks_retry_after_a_real_tool_side_effect() {
    let lookup = tool("lookup", &["key"], |_| "found".to_owned());
    let text = "tool follow-up response was rejected";
    let client = storing(FakeClient::new([
        Reply::from(call_lookup(Some("S0"))),
        refuse(text),
    ]));
    let mut host = host(durable(builder(&client).tools(vec![lookup.clone()])));
    let mut request = request("tool-corr", &["B"]);
    request["enable_tool_calls"] = true.into();
    let answer = host.run(request).await;
    check_failed(&host, "tool-corr", &answer, "ChatClient", text);
    assert_eq!(lookup.call_count(), 1);
    assert_eq!(turns(&client), 2);
}

#[tokio::test]
async fn test_disabled_tools_are_a_no_side_effect_positive_control_even_through_wrappers() {
    let lookup = tool("lookup", &["key"], |_| "found".to_owned());
    // The request allows no tool, and this model calls one all the same.
    let client = storing(FakeClient::default().with_final(call_lookup(Some("S0"))));
    let mut host = host(durable(builder(&client).tools(vec![lookup.clone()])));
    let mut request = request("disabled-corr", &["B"]);
    request["enable_tool_calls"] = json!(false);
    host.run(request).await;
    assert_eq!(lookup.call_count(), 0);
    for (number, request) in client.requests().iter().enumerate() {
        let choice = request.options.tool_choice.clone();
        assert_eq!(
            choice,
            Some(agent_framework_core::ToolChoice::NONE),
            "{number}"
        );
    }
}
