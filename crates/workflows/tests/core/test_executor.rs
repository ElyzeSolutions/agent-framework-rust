use agent_framework_core::types::Message;
use agent_framework_workflows::{
    Context, DataType, DataValue, Executor, WorkflowBuilder, WorkflowData, WorkflowEvent,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::helpers::{named, output_executor, text_executor};

type Nothing = Context<(), ()>;

/// A few allowed texts.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Choice {
    Yes,
    No,
}

impl WorkflowData for Choice {
    fn data_type() -> DataType {
        DataType::named("string")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Request {
    query: String,
    limit: usize,
}

impl WorkflowData for Request {
    fn data_type() -> DataType {
        DataType::named("request")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Response {
    results: Vec<String>,
}

impl WorkflowData for Response {
    fn data_type() -> DataType {
        DataType::named("response")
    }
}

fn takes(executor: &Executor, data: impl WorkflowData) -> bool {
    executor.can_take(&data.into_value())
}

/// The handler that does nothing.
fn quiet<M: WorkflowData, S: 'static, Y: 'static>(
    _: M,
    _: Context<S, Y>,
) -> std::future::Ready<agent_framework_workflows::HandlerResult> {
    std::future::ready(Ok(()))
}

fn silent_answer<Q, A, S: 'static, Y: 'static>(
    _: Q,
    _: A,
    _: Context<S, Y>,
) -> std::future::Ready<agent_framework_workflows::HandlerResult> {
    std::future::ready(Ok(()))
}

fn text() -> DataType {
    String::data_type()
}

fn integer() -> DataType {
    i64::data_type()
}

fn number() -> DataType {
    f64::data_type()
}

fn boolean() -> DataType {
    bool::data_type()
}

const NONE: [DataType; 0] = [];

#[test]
fn test_executor_without_id() {
    let build = Executor::builder("").on(quiet::<String, (), ()>);
    let error = build.build().unwrap_err();
    assert!(
        error
            .message()
            .contains("Executor ID must be a non-empty string")
    );
}

#[test]
fn test_executor_with_valid_handlers() {
    let executor = Executor::builder("test")
        .on(quiet::<String, (), ()>)
        .on(quiet::<i64, (), ()>)
        .build()
        .unwrap();
    assert_eq!(executor.input_types(), [text(), integer()]);
    assert!(takes(&executor, "text".to_owned()));
    assert!(takes(&executor, 42_i64));
    assert!(!takes(&executor, 2.5_f64));
}

#[test]
fn test_executor_handlers_with_output_types() {
    let executor = Executor::builder("test")
        .on(quiet::<String, String, ()>)
        .on(quiet::<i64, i64, ()>)
        .build()
        .unwrap();
    assert_eq!(executor.input_types(), [text(), integer()]);
    assert_eq!(executor.output_types(), [text(), integer()]);
}

#[test]
fn test_executor_literal_message_annotation() {
    let executor = Executor::function("literal", |_: Choice, _: Nothing| async { Ok(()) });
    let executor = executor.unwrap();
    assert!(takes(&executor, "yes".to_owned()));
    assert!(takes(&executor, "no".to_owned()));
    assert!(!takes(&executor, "maybe".to_owned()));
}

#[tokio::test]
async fn test_workflow_with_literal_message_annotation() {
    let start = Executor::function(
        "start",
        |choice: Choice, ctx: Context<(), String>| async move {
            ctx.output(format!("got:{choice:?}"));
            Ok(())
        },
    );
    let workflow = WorkflowBuilder::new(start.unwrap()).build().unwrap();
    let result = workflow.run("yes".to_owned()).await.unwrap();
    assert_eq!(result.outputs::<String>(), ["got:Yes"]);
    assert!(workflow.run("maybe".to_owned()).await.is_err());
}

fn collector() -> Executor {
    Executor::function("collector", quiet::<String, (), ()>).unwrap()
}

fn invoked(event: &WorkflowEvent) -> (&str, DataValue) {
    (event.executor_id().unwrap(), event.data().unwrap().clone())
}

/// The data of all `executor_completed` events of an executor.
fn completed(events: &[WorkflowEvent], id: &str) -> Vec<Vec<DataValue>> {
    let events = events.iter().filter_map(|event| match event {
        WorkflowEvent::ExecutorCompleted { executor_id, data } if &**executor_id == id => {
            Some(data.clone())
        }
        _ => None,
    });
    events.collect()
}

fn texts(values: &[DataValue]) -> Vec<String> {
    values.iter().map(|value| value.get().unwrap()).collect()
}

#[tokio::test]
async fn test_executor_invoked_event_contains_input_data() {
    let upper = text_executor("upper");
    let build = WorkflowBuilder::new(&upper).edge(&upper, collector());
    let result = build.build().unwrap().run("hello world".to_owned());
    let result = result.await.unwrap();
    let events = named(result.events(), "executor_invoked");
    let events: Vec<_> = events.into_iter().map(invoked).collect();
    let expected = [
        ("upper", DataValue::new("hello world".to_owned())),
        ("collector", DataValue::new("HELLO WORLD".to_owned())),
    ];
    assert_eq!(events, expected);
}

#[tokio::test]
async fn test_executor_completed_event_contains_sent_messages() {
    let sender = Executor::function("sender", |text: String, ctx: Context<String>| async move {
        ctx.send(format!("{text}-first"));
        ctx.send(format!("{text}-second"));
        Ok(())
    })
    .unwrap();
    let build = WorkflowBuilder::new(&sender).edge(&sender, collector());
    let result = build
        .build()
        .unwrap()
        .run("hello".to_owned())
        .await
        .unwrap();
    let sent = completed(result.events(), "sender");
    assert_eq!(texts(&sent[0]), ["hello-first", "hello-second"]);
    let none: Vec<DataValue> = Vec::new();
    assert_eq!(
        completed(result.events(), "collector"),
        [none.clone(), none]
    );
}

#[tokio::test]
async fn test_executor_completed_event_includes_yielded_outputs() {
    let one = output_executor("yielder");
    let workflow = WorkflowBuilder::new(&one).build().unwrap();
    let result = workflow.run("test".to_owned()).await.unwrap();
    let completed = completed(result.events(), "yielder");
    assert_eq!(completed.len(), 1);
    assert_eq!(texts(&completed[0]), ["test"]);
    assert_eq!(result.outputs::<String>(), ["test"]);
}

#[tokio::test]
async fn test_executor_events_with_complex_message_types() {
    let processor = Executor::function(
        "processor",
        |request: Request, ctx: Context<Response>| async move {
            let results = vec![request.query.to_uppercase(); request.limit];
            ctx.send(Response { results });
            Ok(())
        },
    )
    .unwrap();
    let collector = Executor::function("collector", quiet::<Response, (), ()>).unwrap();
    let build = WorkflowBuilder::new(&processor).edge(&processor, collector);
    let input = Request {
        query: "hello".to_owned(),
        limit: 3,
    };
    let result = build.build().unwrap().run(input.clone()).await.unwrap();
    let events = named(result.events(), "executor_invoked");
    // The events hold the Rust values, not a copy that went through JSON.
    assert_eq!(events[0].data().unwrap().downcast_ref(), Some(&input));
    let expected = Response {
        results: vec!["HELLO".to_owned(); 3],
    };
    assert_eq!(events[1].data().unwrap().downcast_ref(), Some(&expected));
    let completed = completed(result.events(), "processor");
    assert_eq!(completed[0].len(), 1);
    assert_eq!(completed[0][0].downcast_ref(), Some(&expected));
}

#[test]
fn test_executor_output_types_property() {
    let none = Executor::function("1", quiet::<String, (), ()>).unwrap();
    assert_eq!(none.output_types(), NONE);
    let single = Executor::function("2", quiet::<String, i64, ()>).unwrap();
    assert_eq!(single.output_types(), [integer()]);
    let union = Executor::function("3", quiet::<String, (i64, String), ()>).unwrap();
    assert_eq!(union.output_types(), [integer(), text()]);
    let several = Executor::builder("4")
        .on(quiet::<String, i64, ()>)
        .on(quiet::<i64, bool, ()>)
        .build()
        .unwrap();
    assert_eq!(several.output_types(), [integer(), boolean()]);
}

#[test]
fn test_executor_workflow_output_types_property() {
    let none = Executor::function("1", quiet::<String, i64, ()>).unwrap();
    assert_eq!(none.workflow_output_types(), NONE);
    let single = Executor::function("2", quiet::<String, i64, String>).unwrap();
    assert_eq!(single.workflow_output_types(), [text()]);
    let union = Executor::function("3", quiet::<String, i64, (String, bool)>).unwrap();
    assert_eq!(union.workflow_output_types(), [text(), boolean()]);
    let several = Executor::builder("4")
        .on(quiet::<String, i64, String>)
        .on(quiet::<i64, bool, f64>)
        .build()
        .unwrap();
    assert_eq!(several.workflow_output_types(), [text(), number()]);
    let only = Executor::function("5", quiet::<String, (), String>).unwrap();
    assert_eq!(only.workflow_output_types(), [text()]);
    assert_eq!(only.output_types(), NONE);
}

#[test]
fn test_executor_output_and_workflow_output_types_combined() {
    let dual = Executor::function("dual", quiet::<String, i64, String>).unwrap();
    assert_eq!(dual.output_types(), [integer()]);
    assert_eq!(dual.workflow_output_types(), [text()]);
}

#[test]
fn test_executor_output_types_includes_response_handlers() {
    let executor = Executor::builder("request_response")
        .on(quiet::<String, i64, ()>)
        .on_answer(silent_answer::<String, bool, f64, ()>)
        .build()
        .unwrap();
    assert_eq!(executor.output_types(), [integer(), number()]);
}

#[test]
fn test_executor_workflow_output_types_includes_response_handlers() {
    let executor = Executor::builder("request_response")
        .on(quiet::<String, i64, String>)
        .on_answer(silent_answer::<String, bool, f64, bool>)
        .build()
        .unwrap();
    assert_eq!(executor.workflow_output_types(), [text(), boolean()]);
    assert_eq!(executor.output_types(), [integer(), number()]);
}

#[test]
fn test_executor_multiple_response_handlers_output_types() {
    let executor = Executor::builder("multi_response")
        .on(quiet::<String, i64, ()>)
        .on_answer(silent_answer::<String, bool, f64, ()>)
        .on_answer(silent_answer::<i64, bool, bool, ()>)
        .build()
        .unwrap();
    assert_eq!(executor.output_types(), [integer(), number(), boolean()]);
}

#[test]
fn test_executor_response_handler_union_output_types() {
    let executor = Executor::builder("union_response")
        .on(quiet::<String, (), ()>)
        .on_answer(silent_answer::<String, bool, (i64, String, f64), (bool, i64)>)
        .build()
        .unwrap();
    assert_eq!(executor.output_types(), [integer(), text(), number()]);
    assert_eq!(executor.workflow_output_types(), [boolean(), integer()]);
}

#[tokio::test]
async fn test_executor_invoked_event_data_not_mutated_by_handler() {
    let mutator = Executor::function(
        "Mutator",
        |mut messages: Vec<Message>, ctx: Context<Vec<Message>>| async move {
            messages.push(Message::assistant("Added by executor"));
            ctx.send(messages);
            Ok(())
        },
    );
    let workflow = WorkflowBuilder::new(mutator.unwrap()).build().unwrap();
    let result = workflow.run(vec![Message::user("hello")]).await.unwrap();
    let events = named(result.events(), "executor_invoked");
    let messages: Vec<Message> = events[0].data().unwrap().get().unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].text(), "hello");
}

/// A handler for two types.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum TextOrInteger {
    Integer(i64),
    Text(String),
}

impl WorkflowData for TextOrInteger {
    fn data_type() -> DataType {
        DataType::OneOf(vec![text(), integer()])
    }
}

mod test_handler_explicit_types {
    use super::*;

    #[test]
    fn test_handler_with_explicit_union_input_type() {
        let executor = Executor::function("union", quiet::<TextOrInteger, (), ()>).unwrap();
        assert!(takes(&executor, "hello".to_owned()));
        assert!(takes(&executor, 42_i64));
        assert!(!takes(&executor, 2.5_f64));
    }

    #[test]
    fn test_handler_with_explicit_union_output_type() {
        let all = quiet::<String, (String, i64, bool), ()>;
        let executor = Executor::function("union", all).unwrap();
        assert_eq!(executor.output_types(), [text(), integer(), boolean()]);
        // A type for several types counts as all of them.
        let executor = Executor::function("one", quiet::<String, TextOrInteger, ()>).unwrap();
        assert_eq!(executor.output_types(), [text(), integer()]);
    }

    #[test]
    fn test_handler_with_union_workflow_output_type() {
        let executor = Executor::function("one", quiet::<String, (), TextOrInteger>).unwrap();
        assert_eq!(executor.workflow_output_types(), [text(), integer()]);
    }

    #[test]
    fn test_handler_fallback_to_introspection_when_no_explicit_types() {
        let executor = Executor::function("one", quiet::<String, i64, ()>).unwrap();
        assert_eq!(executor.input_types(), [text()]);
        assert_eq!(executor.output_types(), [integer()]);
    }

    #[test]
    fn test_handler_fallback_to_introspection_for_workflow_output_type() {
        let executor = Executor::function("one", quiet::<String, i64, bool>).unwrap();
        assert_eq!(executor.output_types(), [integer()]);
        assert_eq!(executor.workflow_output_types(), [boolean()]);
    }
}

#[test]
fn test_handler_allows_concrete_types() {
    let executor = Executor::function("concrete", quiet::<String, String, ()>).unwrap();
    assert_eq!(executor.input_types(), [text()]);
    assert!(executor.can_take(&DataValue::json(json!("plain JSON"))));
}
