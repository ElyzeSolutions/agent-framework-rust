//! `TestResponseStreamResultHooks`: something changes the final answer.

use agent_framework_core::types::ChatResponse;
use serde_json::json;

use super::{Events, Look, OnAnswer, answer, numbered};

fn mark(key: &'static str) -> impl FnOnce(ChatResponse) -> super::Result<ChatResponse> {
    move |mut answer| {
        let properties = &mut answer.additional_properties;
        properties.insert(key.to_owned(), json!(true));
        Ok(answer)
    }
}

#[tokio::test]
async fn test_result_hook_called_after_finalizer() {
    let stream = numbered(2).map_response(mark("processed"));
    let answer = stream.finish().await.unwrap();
    assert_eq!(answer.additional_properties["processed"], true);
    assert_eq!(answer.text(), "update_0update_1");
}

#[tokio::test]
async fn test_result_hook_can_transform_result() {
    let stream = numbered(2).map_response(|found| Ok(answer(format!("[{found}]"))));
    let answer = stream.finish().await.unwrap();
    assert_eq!(answer.text(), "[update_0update_1]");
}

#[tokio::test]
async fn test_multiple_result_hooks_chained() {
    let stream = numbered(1)
        .map_response(|found| Ok(answer(format!("prefix_{found}"))))
        .map_response(|found| Ok(answer(format!("{found}_suffix"))));
    let answer = stream.finish().await.unwrap();
    assert_eq!(answer.text(), "prefix_update_0_suffix");
}

#[tokio::test]
async fn test_result_hook_returning_none_keeps_previous() {
    let events = Events::default();
    let stream = numbered(2).watch(Look(events.clone()));
    let answer = stream.finish().await.unwrap();
    assert_eq!(events.all(), ["update", "update", "end"]);
    assert_eq!(answer.text(), "update_0update_1");
}

#[tokio::test]
async fn test_with_result_hook_fluent_api() {
    let stream = numbered(2).map_response(mark("via_fluent"));
    let answer = stream.finish().await.unwrap();
    assert_eq!(answer.additional_properties["via_fluent"], true);
}

#[tokio::test]
async fn test_async_result_hook() {
    let stream = numbered(2).watch(OnAnswer::new(|found: ChatResponse| async move {
        tokio::task::yield_now().await;
        Ok(answer(format!("async_{found}")))
    }));
    let answer = stream.finish().await.unwrap();
    assert_eq!(answer.text(), "async_update_0update_1");
}
