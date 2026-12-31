use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Error, Result};
use agent_framework_workflows::{
    Condition, Context, DataType, DataValue, DeliveryStatus, Edge, EdgeGroup, EdgeRunner, Executor,
    RunnerContext, Selection, SwitchCase, WorkflowData, WorkflowGraph, WorkflowMessage,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::helpers::{MockMessage, mock};

mod tracing;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SecondMessage {
    second: Value,
}

impl WorkflowData for SecondMessage {
    fn data_type() -> DataType {
        DataType::named("second_message")
    }
}

/// One of both messages.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum Either {
    First(MockMessage),
    Second(SecondMessage),
}

impl WorkflowData for Either {
    fn data_type() -> DataType {
        DataType::OneOf(vec![MockMessage::data_type(), SecondMessage::data_type()])
    }
}

/// Remembers which executor got what.
#[derive(Clone, Default)]
struct Calls(Arc<Mutex<Vec<(String, Value)>>>);

impl Calls {
    fn node<M: WorkflowData>(&self, id: &str) -> Executor {
        let (calls, own_id) = (self.clone(), id.to_owned());
        Executor::function(id, move |message: M, _: Context| {
            let data = message.into_value().to_json().unwrap();
            calls.0.lock().unwrap().push((own_id.clone(), data));
            async { Ok(()) }
        })
        .unwrap()
    }

    fn nobody(&self) -> bool {
        self.0.lock().unwrap().is_empty()
    }

    /// The ids of the executors in the order of their calls. The next check begins without calls.
    fn take(&self) -> Vec<String> {
        let calls = std::mem::take(&mut *self.0.lock().unwrap());
        calls.into_iter().map(|(id, _)| id).collect()
    }
}

/// A group with the executors `source`, `one`, `two` and `three`.
fn runner(calls: &Calls, group: Result<EdgeGroup>) -> EdgeRunner {
    let ids = ["source", "one", "two", "three"];
    let executors = ids.map(|id| calls.node::<MockMessage>(id)).into();
    let graph = WorkflowGraph::new("source", executors, Vec::new()).unwrap();
    EdgeRunner::new(group.unwrap(), &graph).unwrap()
}

/// A fan-in of the executors `one` and `two`.
fn fan_in(target: &Executor) -> EdgeRunner {
    let none = Calls::default();
    let executors = vec![
        none.node::<MockMessage>("one"),
        none.node::<MockMessage>("two"),
        target.clone(),
    ];
    let graph = WorkflowGraph::new("one", executors, Vec::new()).unwrap();
    let group = EdgeGroup::fan_in(["one", "two"], target.id()).unwrap();
    EdgeRunner::new(group, &graph).unwrap()
}

fn message(data: impl WorkflowData) -> WorkflowMessage {
    WorkflowMessage::new(data.into_value(), "source")
}

async fn deliver(runner: &EdgeRunner, message: WorkflowMessage) -> Result<bool> {
    let status = runner.deliver(message, &RunnerContext::new()).await?;
    Ok(status.is_handled())
}

async fn sent(runner: &EdgeRunner, message: WorkflowMessage) -> bool {
    deliver(runner, message).await.unwrap()
}

fn is_test() -> Condition {
    Condition::new("is_test", |message: &MockMessage| message.data == "test")
}

fn negative() -> Condition {
    Condition::new("negative", |message: &MockMessage| number(message) < 0)
}

fn number(message: &MockMessage) -> i64 {
    message.data.as_i64().unwrap()
}

fn case(condition: Condition, target: &str) -> SwitchCase {
    SwitchCase::Case {
        condition,
        target_id: target.to_owned(),
    }
}

fn otherwise(target: &str) -> SwitchCase {
    SwitchCase::Default {
        target_id: target.to_owned(),
    }
}

fn select(chosen: &'static [&'static str]) -> Selection {
    Selection::new("fixed", |_: &Value, _| {
        chosen.iter().map(|id| (*id).to_owned()).collect()
    })
}

fn fan_out(selection: Option<Selection>) -> Result<EdgeGroup> {
    EdgeGroup::fan_out("source", ["one", "two"], selection)
}

fn switch(cases: Vec<SwitchCase>) -> Result<EdgeGroup> {
    EdgeGroup::switch("source", cases)
}

fn edges(group: &EdgeGroup) -> Vec<(&str, &str)> {
    let edges = group.edges().iter();
    edges
        .map(|edge| (edge.source_id(), edge.target_id()))
        .collect()
}

fn error_text(result: Result<EdgeGroup>) -> String {
    result.unwrap_err().message().to_owned()
}

#[test]
fn test_create_edge() {
    let edge = Edge::new("source_executor", "target_executor", None).unwrap();
    assert_eq!(edge.source_id(), "source_executor");
    assert_eq!(edge.target_id(), "target_executor");
    assert_eq!(edge.id(), "source_executor->target_executor");
}

#[tokio::test]
async fn test_edge_should_route() {
    let edge = Edge::new("source", "target", None).unwrap();
    assert!(edge.is_open(&DataValue::new(mock("test"))).await.unwrap());
}

#[test]
fn test_single_edge_group() {
    let group = EdgeGroup::single("source", "target", None).unwrap();
    assert_eq!(group.source_ids(), ["source"]);
    assert_eq!(group.target_ids(), ["target"]);
    assert_eq!(edges(&group), [("source", "target")]);
}

#[test]
fn test_single_edge_group_with_condition() {
    let group = EdgeGroup::single("source", "target", Some(is_test())).unwrap();
    assert_eq!(edges(&group), [("source", "target")]);
    assert_eq!(group.edges()[0].condition().unwrap().name(), "is_test");
}

#[tokio::test]
async fn test_single_edge_group_send_message() {
    let runner = runner(&Calls::default(), EdgeGroup::single("source", "one", None));
    assert!(sent(&runner, message(mock("test"))).await);
}

#[tokio::test]
async fn test_single_edge_group_send_message_with_target() {
    let runner = runner(&Calls::default(), EdgeGroup::single("source", "one", None));
    assert!(sent(&runner, message(mock("test")).to("one")).await);
}

#[tokio::test]
async fn test_single_edge_group_send_message_with_invalid_target() {
    let calls = Calls::default();
    let runner = runner(&calls, EdgeGroup::single("source", "one", None));
    assert!(!sent(&runner, message(mock("test")).to("invalid_target")).await);
    assert!(calls.nobody());
}

#[tokio::test]
async fn test_single_edge_group_send_message_with_invalid_data() {
    let calls = Calls::default();
    let runner = runner(&calls, EdgeGroup::single("source", "one", None));
    assert!(!sent(&runner, message("invalid_data".to_owned())).await);
    assert!(calls.nobody());
}

#[tokio::test]
async fn test_single_edge_group_send_message_with_condition_pass() {
    let calls = Calls::default();
    let group = EdgeGroup::single("source", "one", Some(is_test()));
    assert!(sent(&runner(&calls, group), message(mock("test"))).await);
    let calls = calls.0.lock().unwrap().clone();
    assert_eq!(
        calls,
        [("one".to_owned(), serde_json::json!({"data": "test"}))]
    );
}

#[tokio::test]
async fn test_single_edge_group_send_message_with_condition_fail() {
    let calls = Calls::default();
    let group = EdgeGroup::single("source", "one", Some(is_test()));
    assert!(sent(&runner(&calls, group), message(mock("different"))).await);
    assert!(calls.nobody());
}

#[test]
fn test_source_edge_group() {
    let group = fan_out(None).unwrap();
    assert_eq!(group.source_ids(), ["source"]);
    assert_eq!(group.target_ids(), ["one", "two"]);
    assert_eq!(edges(&group), [("source", "one"), ("source", "two")]);
}

#[test]
fn test_source_edge_group_invalid_number_of_targets() {
    let text = error_text(EdgeGroup::fan_out("source", ["one"], None));
    assert!(text.contains("FanOutEdgeGroup must contain at least two targets"));
}

#[tokio::test]
async fn test_source_edge_group_send_message() {
    let calls = Calls::default();
    let runner = runner(&calls, fan_out(None));
    assert!(sent(&runner, message(mock("test"))).await);
    assert_eq!(calls.take(), ["one", "two"]);
}

#[tokio::test]
async fn test_source_edge_group_send_message_with_target() {
    let calls = Calls::default();
    let runner = runner(&calls, fan_out(None));
    assert!(sent(&runner, message(mock("test")).to("one")).await);
    assert_eq!(calls.take(), ["one"]);
}

#[tokio::test]
async fn test_source_edge_group_send_message_with_invalid_target() {
    let runner = runner(&Calls::default(), fan_out(None));
    assert!(!sent(&runner, message(mock("test")).to("invalid_target")).await);
}

#[tokio::test]
async fn test_source_edge_group_send_message_with_invalid_data() {
    let runner = runner(&Calls::default(), fan_out(None));
    assert!(!sent(&runner, message("invalid_data".to_owned())).await);
}

#[tokio::test]
async fn test_source_edge_group_send_message_only_one_successful_send() {
    let calls = Calls::default();
    let executors = vec![
        calls.node::<MockMessage>("one"),
        calls.node::<SecondMessage>("two"),
    ];
    let graph = WorkflowGraph::new("one", executors, Vec::new()).unwrap();
    let runner = EdgeRunner::new(fan_out(None).unwrap(), &graph).unwrap();
    assert!(sent(&runner, message(mock("test"))).await);
    assert_eq!(calls.take(), ["one"]);
}

#[test]
fn test_source_edge_group_with_selection_func() {
    let group = fan_out(Some(select(&["one"]))).unwrap();
    assert_eq!(group.source_ids(), ["source"]);
    assert_eq!(group.target_ids(), ["one", "two"]);
    assert_eq!(edges(&group), [("source", "one"), ("source", "two")]);
}

#[tokio::test]
async fn test_source_edge_group_with_selection_func_send_message() {
    let calls = Calls::default();
    let runner = runner(&calls, fan_out(Some(select(&["one", "two"]))));
    assert!(sent(&runner, message(mock("test"))).await);
    assert_eq!(calls.take(), ["one", "two"]);
}

#[tokio::test]
async fn test_source_edge_group_with_selection_func_send_message_with_invalid_selection_result() {
    let calls = Calls::default();
    let runner = runner(&calls, fan_out(Some(select(&["one", "invalid_target"]))));
    assert!(deliver(&runner, message(mock("test"))).await.is_err());
    assert!(calls.nobody());
}

#[tokio::test]
async fn test_source_edge_group_with_selection_func_send_message_with_duplicate_selection() {
    let calls = Calls::default();
    let runner = runner(&calls, fan_out(Some(select(&["one", "one", "two"]))));
    assert!(sent(&runner, message(mock("test"))).await);
    assert_eq!(calls.take(), ["one", "two"]);
}

#[tokio::test]
async fn test_source_edge_group_with_selection_func_send_message_with_duplicate_selection_keeps_order()
 {
    let calls = Calls::default();
    let runner = runner(&calls, fan_out(Some(select(&["two", "one", "two"]))));
    assert!(sent(&runner, message(mock("test"))).await);
    assert_eq!(calls.take(), ["two", "one"]);
}

#[tokio::test]
async fn test_source_edge_group_with_selection_func_send_message_with_target() {
    let calls = Calls::default();
    let runner = runner(&calls, fan_out(Some(select(&["one", "two"]))));
    assert!(sent(&runner, message(mock("test")).to("one")).await);
    assert_eq!(calls.take(), ["one"]);
}

#[tokio::test]
async fn test_source_edge_group_with_selection_func_send_message_with_target_not_in_selection() {
    let runner = runner(&Calls::default(), fan_out(Some(select(&["one"]))));
    assert!(!sent(&runner, message(mock("test")).to("two")).await);
}

#[tokio::test]
async fn test_source_edge_group_with_selection_func_send_message_with_invalid_data() {
    let runner = runner(&Calls::default(), fan_out(Some(select(&["one", "two"]))));
    assert!(!sent(&runner, message("invalid_data".to_owned())).await);
}

#[tokio::test]
async fn test_source_edge_group_with_selection_func_send_message_with_target_invalid_data() {
    let runner = runner(&Calls::default(), fan_out(Some(select(&["one", "two"]))));
    assert!(!sent(&runner, message("invalid_data".to_owned()).to("one")).await);
}

#[test]
fn test_target_edge_group() {
    let group = EdgeGroup::fan_in(["one", "two"], "target").unwrap();
    assert_eq!(group.source_ids(), ["one", "two"]);
    assert_eq!(group.target_ids(), ["target"]);
    assert_eq!(edges(&group), [("one", "target"), ("two", "target")]);
}

#[test]
fn test_target_edge_group_invalid_number_of_sources() {
    let text = error_text(EdgeGroup::fan_in(["one"], "target"));
    assert!(text.contains("FanInEdgeGroup must contain at least two sources"));
}

fn from(source: &str, data: impl WorkflowData) -> WorkflowMessage {
    WorkflowMessage::new(data.into_value(), source)
}

#[tokio::test]
async fn test_target_edge_group_send_message_buffer() {
    let calls = Calls::default();
    let runner = fan_in(&calls.node::<Vec<MockMessage>>("target"));
    let context = RunnerContext::new();
    // The second round shows that the buffer is empty again.
    for _ in 0..2 {
        let status = runner.deliver(from("one", mock("test")), &context).await;
        assert_eq!(status.unwrap(), DeliveryStatus::Buffered);
        assert!(calls.nobody());
        let status = runner.deliver(from("two", mock("test")), &context).await;
        assert_eq!(status.unwrap(), DeliveryStatus::Delivered);
        assert_eq!(calls.take(), ["target"]);
    }
}

#[tokio::test]
async fn test_target_edge_group_send_message_with_invalid_target() {
    let runner = fan_in(&Calls::default().node::<Vec<MockMessage>>("target"));
    assert!(!sent(&runner, from("one", mock("test")).to("invalid_target")).await);
}

#[tokio::test]
async fn test_target_edge_group_send_message_with_invalid_data() {
    let runner = fan_in(&Calls::default().node::<Vec<MockMessage>>("target"));
    assert!(!sent(&runner, from("one", "invalid_data".to_owned())).await);
}

fn second() -> SecondMessage {
    SecondMessage {
        second: "test".into(),
    }
}

#[tokio::test]
async fn test_fan_in_edge_group_with_multiple_message_types() {
    let calls = Calls::default();
    let runner = fan_in(&calls.node::<Vec<Either>>("target"));
    assert!(sent(&runner, from("one", mock("test"))).await);
    assert!(sent(&runner, from("two", second())).await);
    assert_eq!(calls.take(), ["target"]);
}

#[tokio::test]
async fn test_fan_in_edge_group_with_multiple_message_types_failed() {
    // Each message alone has a handler, both together have none.
    let target = Executor::builder("target")
        .on(|_: Vec<MockMessage>, _: Context| async { Ok(()) })
        .on(|_: Vec<SecondMessage>, _: Context| async { Ok(()) })
        .build()
        .unwrap();
    let runner = fan_in(&target);
    assert!(sent(&runner, from("one", mock("test"))).await);
    assert!(deliver(&runner, from("two", second())).await.is_err());
}

/// Which executor gets this number.
async fn chosen(runner: &EdgeRunner, calls: &Calls, number: i64) -> Vec<String> {
    assert!(sent(runner, message(mock(number))).await);
    calls.take()
}

#[tokio::test]
async fn test_switch_case_edge_group() {
    let group = switch(vec![case(negative(), "one"), otherwise("two")]).unwrap();
    assert_eq!(group.source_ids(), ["source"]);
    assert_eq!(group.target_ids(), ["one", "two"]);
    assert_eq!(edges(&group), [("source", "one"), ("source", "two")]);
    let calls = Calls::default();
    let runner = runner(&calls, Ok(group));
    assert_eq!(chosen(&runner, &calls, -1).await, ["one"]);
    assert_eq!(chosen(&runner, &calls, 1).await, ["two"]);
}

#[tokio::test]
async fn test_switch_case_edge_group_cases_share_a_target() {
    let is = |wanted: i64| Condition::new("is", move |one: &MockMessage| number(one) == wanted);
    let group = switch(vec![
        case(negative(), "two"),
        case(is(0), "one"),
        case(is(1), "two"),
        otherwise("one"),
    ])
    .unwrap();
    assert_eq!(edges(&group), [("source", "two"), ("source", "one")]);
    assert_eq!(group.target_ids(), ["two", "one"]);
    let calls = Calls::default();
    let runner = runner(&calls, Ok(group));
    for (number, target) in [(-1, "two"), (0, "one"), (1, "two"), (2, "one")] {
        assert_eq!(chosen(&runner, &calls, number).await, [target], "{number}");
    }
}

#[test]
fn test_switch_case_edge_group_invalid_number_of_cases() {
    let text = error_text(switch(vec![case(negative(), "one")]));
    assert!(text.contains(
        "SwitchCaseEdgeGroup must contain at least two cases (including the default case)."
    ));
    let text = error_text(switch(vec![
        case(negative(), "one"),
        case(is_test(), "one"),
    ]));
    assert!(text.contains("SwitchCaseEdgeGroup must contain exactly one default case."));
}

#[test]
fn test_switch_case_edge_group_invalid_number_of_default_cases() {
    let cases = vec![case(negative(), "one"), otherwise("two"), otherwise("two")];
    let text = error_text(switch(cases));
    assert!(text.contains("SwitchCaseEdgeGroup must contain exactly one default case."));
}

#[tokio::test]
async fn test_switch_case_edge_group_send_message() {
    let calls = Calls::default();
    let cases = vec![case(negative(), "one"), otherwise("two")];
    let runner = runner(&calls, switch(cases));
    assert_eq!(chosen(&runner, &calls, -1).await.len(), 1);
    assert_eq!(chosen(&runner, &calls, 1).await.len(), 1);
}

/// A condition that fails with this text.
fn broken(text: &'static str) -> Condition {
    Condition::future(
        "broken",
        move |_: MockMessage| async move { Err(text.into()) },
    )
}

#[tokio::test]
async fn test_switch_case_edge_group_send_message_condition_error_propagates() {
    let calls = Calls::default();
    let cases = vec![case(broken("condition is broken"), "one"), otherwise("two")];
    let runner = runner(&calls, switch(cases));
    let error: Error = deliver(&runner, message(mock(1))).await.unwrap_err();
    assert!(error.to_string().contains("condition is broken"));
    assert!(calls.nobody());
}

#[tokio::test]
async fn test_fan_out_edge_group_send_message_with_target_outside_group() {
    // The condition is not asked for a message to somebody else.
    let cases = vec![case(broken("condition is broken"), "one"), otherwise("two")];
    let runner = runner(&Calls::default(), switch(cases));
    assert!(!sent(&runner, message(mock(1)).to("unrelated_executor")).await);
}

#[tokio::test]
async fn test_fan_out_edge_group_send_message_with_unhandleable_data() {
    let asked = Arc::new(Mutex::new(0));
    let count = Arc::clone(&asked);
    let selection = Selection::new("count", move |_: &Value, targets| {
        *count.lock().unwrap() += 1;
        targets.to_vec()
    });
    let runner = runner(&Calls::default(), fan_out(Some(selection)));
    assert!(!sent(&runner, message("invalid_data".to_owned())).await);
    assert_eq!(*asked.lock().unwrap(), 0);
}

#[tokio::test]
async fn test_switch_case_edge_group_send_message_with_invalid_target() {
    let cases = vec![case(negative(), "one"), otherwise("two")];
    let runner = runner(&Calls::default(), switch(cases));
    assert!(!sent(&runner, message(mock(-1)).to("invalid_target")).await);
}

#[tokio::test]
async fn test_switch_case_edge_group_send_message_with_valid_target() {
    let cases = vec![case(negative(), "one"), otherwise("two")];
    let runner = runner(&Calls::default(), switch(cases));
    assert!(!sent(&runner, message(mock(1)).to("one")).await);
    assert!(sent(&runner, message(mock(-1)).to("one")).await);
}

#[tokio::test]
async fn test_switch_case_edge_group_send_message_with_invalid_data() {
    let cases = vec![case(negative(), "one"), otherwise("two")];
    let runner = runner(&Calls::default(), switch(cases));
    assert!(!sent(&runner, message("invalid_data".to_owned())).await);
}

fn slow_negative() -> Condition {
    Condition::future("slow_negative", |message: MockMessage| async move {
        tokio::task::yield_now().await;
        Ok(number(&message) < 0)
    })
}

#[tokio::test]
async fn test_switch_case_edge_group_async_condition_matches() {
    let calls = Calls::default();
    let cases = vec![case(slow_negative(), "one"), otherwise("two")];
    let runner = runner(&calls, switch(cases));
    assert_eq!(chosen(&runner, &calls, -1).await, ["one"]);
}

#[tokio::test]
async fn test_switch_case_edge_group_async_condition_fallthrough_to_default() {
    let calls = Calls::default();
    let cases = vec![case(slow_negative(), "one"), otherwise("two")];
    let runner = runner(&calls, switch(cases));
    assert_eq!(chosen(&runner, &calls, 10).await, ["two"]);
}

#[tokio::test]
async fn test_switch_case_edge_group_mixed_sync_and_async_conditions_order() {
    let calls = Calls::default();
    let large = |message: MockMessage| async move { Ok(number(&message) > 100) };
    let runner = runner(
        &calls,
        switch(vec![
            case(Condition::future("large", large), "one"),
            case(
                Condition::new("positive", |one: &MockMessage| number(one) > 0),
                "two",
            ),
            otherwise("three"),
        ]),
    );
    for (number, target) in [(150, "one"), (50, "two"), (-10, "three")] {
        assert_eq!(chosen(&runner, &calls, number).await, [target]);
    }
}

#[tokio::test]
async fn test_switch_case_edge_group_async_condition_error_propagates() {
    let calls = Calls::default();
    let failing = Condition::future("failing", |_: MockMessage| async {
        tokio::task::yield_now().await;
        Err("async failure".into())
    });
    let runner = runner(&calls, switch(vec![case(failing, "one"), otherwise("two")]));
    let error = deliver(&runner, message(mock(1))).await.unwrap_err();
    assert!(error.to_string().contains("async failure"));
    assert!(calls.nobody());
}

#[tokio::test]
async fn test_fan_out_edge_group_with_async_selection_func() {
    let calls = Calls::default();
    let selection = Selection::future("slow", |_: Value, _| async {
        tokio::task::yield_now().await;
        Ok(vec!["one".to_owned()])
    });
    let runner = runner(&calls, fan_out(Some(selection)));
    assert!(sent(&runner, message(mock(1))).await);
    assert_eq!(calls.take(), ["one"]);
}

#[tokio::test]
async fn test_switch_case_edge_group_sync_match_skips_later_async_predicate() {
    let calls = Calls::default();
    let is_one = Condition::new("is_one", |one: &MockMessage| number(one) == 1);
    let runner = runner(
        &calls,
        switch(vec![
            case(is_one, "one"),
            case(broken("Should never be called"), "two"),
            otherwise("three"),
        ]),
    );
    assert_eq!(chosen(&runner, &calls, 1).await, ["one"]);
}

#[tokio::test]
async fn test_switch_case_edge_group_async_condition_cancellation() {
    let calls = Calls::default();
    let never = Condition::future("never", |_: MockMessage| std::future::pending());
    let asked = Arc::new(Mutex::new(false));
    let seen = Arc::clone(&asked);
    let later = Condition::new("later", move |_: &MockMessage| {
        *seen.lock().unwrap() = true;
        true
    });
    let runner = runner(
        &calls,
        switch(vec![
            case(never, "one"),
            case(later, "two"),
            otherwise("three"),
        ]),
    );
    // The caller goes away while the first condition works.
    let limit = std::time::Duration::from_millis(20);
    let result = tokio::time::timeout(limit, deliver(&runner, message(mock(1)))).await;
    assert!(result.is_err());
    assert!(calls.nobody());
    assert!(!*asked.lock().unwrap());
}

#[tokio::test]
async fn test_fan_out_edge_group_with_async_selection_func_invalid_result_raises() {
    let calls = Calls::default();
    let selection = Selection::future("wrong", |_: Value, _| async {
        Ok(vec!["one".to_owned(), "invalid_target_id".to_owned()])
    });
    let runner = runner(&calls, fan_out(Some(selection)));
    assert!(deliver(&runner, message(mock(1))).await.is_err());
    assert!(calls.nobody());
}
