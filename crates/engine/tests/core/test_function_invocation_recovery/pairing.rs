//! A batch stops. Each call gets its own result, or one that says why it has none. A provider can use one `call_id` for two calls, so
//! the `call_id` alone never decides.

use std::sync::Arc;

use agent_framework_core::types::{Content, FunctionResult, JsonMap};
use agent_framework_core::{Session, Tool, ToolContext, ToolError};
use agent_framework_testkit::{FakeClient, TestAgent, answer, recorded};
use serde_json::json;
use tokio::sync::Semaphore;

use super::{ABORT_RESULT, IN_JSON, assert_failed, call, call_with_id, failure};

/// Runs calls of these tools at the same time, and gives the recorded results:
///
/// - `works` gives its argument `text`,
/// - `endless` never ends,
/// - `asks` asks a person,
/// - `boom` stops the batch after so many others ended.
async fn stopped_batch(calls: Vec<Content>, ended: u32) -> Vec<(Content, FunctionResult)> {
    let schema = json!({"type": "object"});
    let done = Arc::new(Semaphore::new(0));
    let signal = Arc::clone(&done);
    let works = Tool::with_schema("works", "", schema.clone(), move |values: JsonMap, _| {
        let signal = Arc::clone(&signal);
        async move {
            signal.add_permits(1);
            values["text"].as_str().unwrap().to_owned()
        }
    });
    let endless = Tool::with_schema("endless", "", schema.clone(), |_: JsonMap, _| {
        std::future::pending::<String>()
    });
    let signal = Arc::clone(&done);
    let asks = Tool::with_schema("asks", "", schema.clone(), move |_: JsonMap, _| {
        signal.add_permits(1);
        let mut question = Content::text("not a result");
        question.user_input_request = true;
        std::future::ready(Err::<String, _>(ToolError::NeedsInput(vec![question])))
    });
    let boom = Tool::with_schema("boom", "", schema, move |_: JsonMap, _: ToolContext| {
        let done = Arc::clone(&done);
        async move {
            let _all = done.acquire_many(ended).await.unwrap();
            // The others gave their signal. Now they must also reach their end.
            for _ in 0..10 {
                tokio::task::yield_now().await;
            }
            Err::<String, _>(ToolError::Abort(failure("stop")))
        }
    });
    let client = FakeClient::new([answer(calls)]);
    let agent = TestAgent::with_history(&client, &[works, endless, asks, boom]);
    let session = Session::new();
    let failed = agent.run(&session, ["go"], false).await;
    assert_failed(&failed, "stop");
    let messages = recorded(&session);
    let results = &messages.last().unwrap().contents;
    let results = results.iter().map(|content| {
        let result = content.as_function_result().unwrap().clone();
        (content.clone(), result)
    });
    results.collect()
}

fn texts(results: &[(Content, FunctionResult)]) -> Vec<&str> {
    results.iter().map(|(_, result)| result.text()).collect()
}

fn works(text: &str, id: Option<&str>) -> Content {
    let arguments = json!({"text": text}).to_string();
    let mut content = Content::function_call("c", "works", arguments);
    content.as_function_call_mut().unwrap().id = id.map(str::to_owned);
    content
}

#[tokio::test]
async fn test_pairing_prefers_the_occurrence_id_over_the_call_id() {
    let calls = vec![
        works("first", Some("o1")),
        works("second", Some("o2")),
        call("stop", "boom"),
    ];
    let results = stopped_batch(calls, 2).await;
    assert_eq!(texts(&results), ["first", "second", ABORT_RESULT]);
    let ids: Vec<_> = results
        .iter()
        .map(|(_, result)| result.id.as_deref())
        .collect();
    assert_eq!(ids[..2], [Some("o1"), Some("o2")]);
}

#[tokio::test]
async fn test_pairing_serves_each_completed_group_to_one_call() {
    let calls = vec![
        works("real", None),
        call("c", "endless"),
        call("stop", "boom"),
    ];
    let results = stopped_batch(calls, 1).await;
    assert_eq!(results.len(), 3);
    assert_eq!(results[0].1.text(), "real");
    assert_eq!(results[0].1.exception, None);
    assert_ne!(results[1].1.text(), "real");
    assert_eq!(results[1].1.exception.as_deref(), Some(IN_JSON));
}

#[tokio::test]
async fn test_pairing_reserves_known_occurrences_before_call_id_fallback() {
    let calls = vec![
        works("fallback", None),
        works("exact", Some("occ-2")),
        call("stop", "boom"),
    ];
    let results = stopped_batch(calls, 2).await;
    assert_eq!(texts(&results)[..2], ["fallback", "exact"]);
}

#[tokio::test]
async fn test_pairing_does_not_fallback_between_different_known_occurrences() {
    let calls = vec![
        call_with_id("c", "endless", "occ-1"),
        call_with_id("c", "endless", "occ-2"),
        works("wrong", Some("other")),
        call("stop", "boom"),
    ];
    let results = stopped_batch(calls, 1).await;
    for (_, result) in &results[..2] {
        assert_ne!(result.text(), "wrong");
        assert_eq!(result.exception.as_deref(), Some(IN_JSON));
    }
    assert_eq!(results[2].1.text(), "wrong");
}

#[tokio::test]
async fn test_pairing_gives_a_call_without_results_one_error_result() {
    let unresolved = call_with_id("c1", "asks", "o1").with_property("trace", "kept");
    let results = stopped_batch(vec![unresolved, call("stop", "boom")], 1).await;
    assert_eq!(results.len(), 2);
    let (content, result) = &results[0];
    assert_eq!(
        (result.call_id.as_str(), result.id.as_deref()),
        ("c1", Some("o1"))
    );
    assert_eq!(result.text(), ABORT_RESULT);
    assert_eq!(result.exception.as_deref(), Some(IN_JSON));
    assert_eq!(content.additional_properties["trace"], "kept");
}
