//! The calls of one answer run side by side.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::Tool;
use agent_framework_core::types::{Content, JsonMap};
use agent_framework_testkit::{FakeClient, Play, answer, options, results, say, update};
use serde_json::json;

use super::{arg, call};

type Order = Arc<Mutex<Vec<String>>>;

/// A tool that says when it starts and when it ends.
fn slow(name: &'static str, number: u8, order: &Order) -> Tool {
    let order = Arc::clone(order);
    let schema = json!({"type": "object", "properties": {"arg1": {"type": "string"}}});
    Tool::with_schema(name, "", schema, move |arguments: JsonMap, _| {
        let order = Arc::clone(&order);
        async move {
            order.lock().unwrap().push(format!("{name}_start"));
            tokio::time::sleep(Duration::from_millis(10)).await;
            order.lock().unwrap().push(format!("{name}_end"));
            format!("Result{number} {}", arg(&arguments, "arg1"))
        }
    })
}

fn check_order(order: &Order) {
    let order = order.lock().unwrap();
    assert_eq!(order.len(), 4);
    let (starts, ends) = order.split_at(2);
    assert_eq!(
        starts,
        ["func1_start", "func2_start"],
        "nobody waits for the other"
    );
    assert!(ends.iter().all(|end| end.ends_with("_end")));
}

const RESULTS: [(&str, &str); 2] = [("1", "Result1 value1"), ("2", "Result2 value2")];

#[tokio::test]
async fn test_multiple_function_calls_parallel_execution() {
    let order = Order::default();
    let tools = [slow("func1", 1, &order), slow("func2", 2, &order)];
    let calls = vec![call("1", "func1", "value1"), call("2", "func2", "value2")];
    let client = FakeClient::new([answer(calls), say("done")]);
    let answer = Play::new(&client, options(&tools)).whole().await.unwrap();
    check_order(&order);
    assert_eq!(results(&answer.response.messages), RESULTS);
}

#[tokio::test]
async fn test_streaming_multiple_function_calls_parallel_execution() {
    let order = Order::default();
    let tools = [slow("func1", 1, &order), slow("func2", 2, &order)];
    let client = FakeClient::new([
        vec![
            update(vec![call("1", "func1", "value1")]),
            update(vec![call("2", "func2", "value2")]),
        ],
        vec![update(vec![Content::text("done")])],
    ]);
    let played = Play::new(&client, options(&tools)).stream().await;
    check_order(&order);
    let shown = played.contents().filter_map(Content::as_function_result);
    let shown: Vec<_> = shown
        .map(|result| (result.call_id.as_str(), result.text()))
        .collect();
    assert_eq!(shown, RESULTS);
}
