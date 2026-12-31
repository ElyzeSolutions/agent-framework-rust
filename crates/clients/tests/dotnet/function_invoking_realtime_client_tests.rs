//! `FunctionInvokingRealtimeClientTests` of .NET.

use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_clients::RealtimeToolClient;
use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{Tool, ToolCall, ToolError, from_fn};
use agent_framework_media::realtime::{ClientAction, ServerMessageKind};
use agent_framework_testkit::{failing_tool, tool};
use serde_json::{Value, json};

use crate::live::{Service, answer, call, calls, note, result_of, run};

fn weather(word: &'static str) -> Tool {
    tool("get_weather", &["city"], move |arguments| {
        format!("{word} in {}", arguments["city"].as_str().unwrap())
    })
}

/// The first result that the model got.
fn text(service: &Service) -> String {
    let result = result_of(&service.sent()[0]).unwrap();
    result.text().to_owned()
}

#[tokio::test]
async fn get_streaming_response_async_no_function_calls_passes_through() {
    let service = Service::saying([note("evt_001"), note("evt_002")]);
    let received = run(&RealtimeToolClient::new(service.clone()), Vec::new()).await;
    let ids = received.into_iter().map(|message| message.unwrap().id);
    let ids: Vec<_> = ids.map(Option::unwrap).collect();
    assert_eq!(ids, ["evt_001", "evt_002"]);
    assert_eq!(service.sent().len(), 0);
}

#[tokio::test]
async fn get_streaming_response_async_function_call_invokes_and_injects_result() {
    let service = Service::saying([call("call_001", "get_weather", r#"{"city": "Seattle"}"#)]);
    let client = RealtimeToolClient::new(service.clone());
    let received = run(&client, vec![weather("Sunny")]).await;
    assert_eq!(received.len(), 1);
    let sent = service.sent();
    let [result, respond] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    let result = result_of(result).unwrap();
    assert_eq!(result.call_id, "call_001");
    assert_eq!(result.text(), "Sunny in Seattle");
    let ClientAction::Respond(options) = &respond.action else {
        panic!("{respond:?}");
    };
    assert_eq!(options.output_modalities, Vec::<String>::new());
    assert_eq!(options.tool_choice, None);
}

#[tokio::test]
async fn get_streaming_response_async_function_call_from_additional_tools() {
    let service = Service::saying([call("call_002", "get_weather", r#"{"city": "London"}"#)]);
    let client = RealtimeToolClient::new(service.clone()).with_tools([weather("Rainy")]);
    run(&client, Vec::new()).await;
    assert_eq!(service.log(), ["Rainy in London", "respond"]);
}

#[tokio::test]
async fn get_streaming_response_async_max_iterations_stops_invoking() {
    let ids = ["call_0", "call_1", "call_2", "call_3", "call_4"];
    let service = Service::saying(ids.map(|id| call(id, "counter", "{}")));
    let client = RealtimeToolClient::new(service).with_max_rounds(NonZeroU32::new(2).unwrap());
    let counter = tool("counter", &[], |_| "result".to_owned());
    let received = run(&client, vec![counter.clone()]).await;
    assert_eq!(received.len(), 5);
    assert_eq!(counter.call_count(), 2);
}

#[tokio::test]
async fn get_streaming_response_async_function_invoker_custom_delegate() {
    let service = Service::saying([call("call_custom", "my_func", "{}")]);
    let own = from_fn(|call: &mut ToolCall, _| {
        Box::pin(async move {
            call.output = Some(vec![Content::text("custom_result")]);
            Ok(())
        })
    });
    let client = RealtimeToolClient::new(service.clone()).with_middleware(own);
    let default = tool("my_func", &[], |_| "default".to_owned());
    run(&client, vec![default.clone()]).await;
    assert_eq!(service.log(), ["custom_result", "respond"]);
    assert_eq!(default.call_count(), 0);
}

#[tokio::test]
async fn get_streaming_response_async_unknown_function_sends_error_by_default() {
    let service = Service::saying([call("call_unknown", "nonexistent_func", "{}")]);
    run(&RealtimeToolClient::new(service.clone()), Vec::new()).await;
    assert_eq!(service.sent().len(), 2);
    assert!(text(&service).contains("not found"));
}

#[tokio::test]
async fn get_streaming_response_async_function_error_with_terminate_stops_loop() {
    let service = Service::saying([
        call("call_fail", "fail_func", "{}"),
        answer(ServerMessageKind::RESPONSE_DONE, "should_not_reach"),
    ]);
    let schema = json!({"type": "object", "properties": {}});
    let fail = Tool::with_schema("fail_func", "Fails", schema, |_: JsonMap, _| {
        std::future::ready(Err::<String, _>(ToolError::EndRun(None)))
    });
    let received = run(&RealtimeToolClient::new(service.clone()), vec![fail]).await;
    assert_eq!(received.len(), 1);
    assert_eq!(service.sent().len(), 0);
}

#[tokio::test]
async fn get_streaming_response_async_function_error_includes_detailed_errors() {
    let service = Service::saying([call("call_fail", "fail_func", "{}")]);
    let client = RealtimeToolClient::new(service.clone()).shows_errors_to_model(true);
    run(&client, vec![failing_tool("fail_func", "Something broke")]).await;
    assert_eq!(service.sent().len(), 2);
    assert!(text(&service).contains("Something broke"));
}

#[tokio::test]
async fn get_streaming_response_async_function_error_hides_details_when_not_enabled() {
    let service = Service::saying([call("call_fail2", "fail_func", "{}")]);
    let client = RealtimeToolClient::new(service.clone());
    run(
        &client,
        vec![failing_tool("fail_func", "Secret error info")],
    )
    .await;
    assert!(!text(&service).contains("Secret error info"));
    assert!(text(&service).contains("failed"));
}

#[tokio::test]
async fn get_streaming_response_async_terminate_on_unknown_calls_stops_loop() {
    let service = Service::saying([
        call("call_unknown", "nonexistent_func", "{}"),
        answer(ServerMessageKind::RESPONSE_DONE, "should_not_reach"),
    ]);
    let client = RealtimeToolClient::new(service.clone()).ends_on_unknown_calls(true);
    assert_eq!(run(&client, Vec::new()).await.len(), 1);
    assert_eq!(service.sent().len(), 0);
}

#[tokio::test]
async fn get_streaming_response_async_terminate_on_unknown_calls_false_sends_error() {
    let service = Service::saying([call("call_unknown", "nonexistent_func", "{}")]);
    let client = RealtimeToolClient::new(service.clone()).ends_on_unknown_calls(false);
    assert_eq!(run(&client, Vec::new()).await.len(), 1);
    assert_eq!(service.sent().len(), 2);
    assert!(text(&service).contains("not found"));
}

#[tokio::test]
async fn get_streaming_response_async_concurrent_invocation_invokes_in_parallel() {
    let slow = |id: &str| Content::function_call(id, "slow_func", "{}");
    let service = Service::saying([calls("resp_combined", vec![slow("call_a"), slow("call_b")])]);
    let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let schema: Value = json!({"type": "object", "properties": {}});
    let seen = Arc::clone(&most);
    let slow = Tool::with_schema("slow_func", "Slow", schema, move |_: JsonMap, _| {
        let (now, most) = (Arc::clone(&now), Arc::clone(&seen));
        async move {
            most.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(20)).await;
            now.fetch_sub(1, Ordering::SeqCst);
            "done"
        }
    });
    let client = RealtimeToolClient::new(service.clone()).runs_in_parallel(true);
    run(&client, vec![slow]).await;
    assert_eq!(most.load(Ordering::SeqCst), 2);
    assert_eq!(service.log(), ["done", "done", "respond"]);
}

#[tokio::test]
async fn get_streaming_response_async_non_invocable_tool_terminates_loop() {
    let schema = json!({"type": "object", "properties": {"x": {"type": "string"}}});
    let declaration = Tool::declaration("my_declaration", "A non-invocable tool", schema);
    let service = Service::saying([
        call("call_decl", "my_declaration", "{}"),
        answer(ServerMessageKind::RESPONSE_DONE, "should_not_reach"),
    ]);
    let client = RealtimeToolClient::new(service.clone());
    assert_eq!(run(&client, vec![declaration]).await.len(), 1);
    assert_eq!(service.sent().len(), 0);
}
