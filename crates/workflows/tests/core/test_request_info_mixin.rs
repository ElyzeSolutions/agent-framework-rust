//! Python: `core/tests/workflow/test_request_info_mixin.py`.

#![expect(
    clippy::module_inception,
    reason = "the Python class has the name of its file"
)]

use std::collections::BTreeMap;

use agent_framework_workflows::{
    Context, DataType, DataValue, EdgeGroup, EdgeRunner, Executor, HandlerResult, Memory,
    RequestInfo, RunnerContext, WorkflowData, WorkflowMessage,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::helpers::graph;

type Log = Memory<Vec<String>>;
type Dict = BTreeMap<String, Value>;
type Reply = std::future::Ready<HandlerResult>;

/// A handler that writes down the types of the question and of the answer.
fn note<Q: WorkflowData, A: WorkflowData>(
    log: &Log,
) -> impl Fn(Q, A, Context<String>) -> Reply + Send + Sync + 'static {
    let log = log.clone();
    move |_, _, _| {
        let line = format!("{} -> {}", Q::data_type(), A::data_type());
        log.with(|all| all.push(line));
        std::future::ready(Ok(()))
    }
}

/// An executor that takes texts and does nothing with them.
fn plain() -> agent_framework_workflows::ExecutorBuilder {
    Executor::builder("test_executor").on(|_: String, _: Context| async { Ok(()) })
}

fn supports<Q: WorkflowData, A: WorkflowData>(executor: &Executor) -> bool {
    executor.can_answer(&Q::data_type(), &A::data_type())
}

fn reply<Q: WorkflowData, A: WorkflowData>(question: Q, answer: A) -> WorkflowMessage {
    let request = RequestInfo {
        request_id: "request".into(),
        source_executor_id: "test_executor".into(),
        data: DataValue::new(question),
        response_type: A::data_type(),
    };
    WorkflowMessage::answer(request, DataValue::new(answer))
}

/// Gives an answer to the executor.
async fn answer(executor: &Executor, message: WorkflowMessage) {
    let group = EdgeGroup::internal(executor.id()).unwrap();
    let graph = graph(executor.id(), &[executor], Vec::new());
    let runner = EdgeRunner::new(group, &graph).unwrap();
    let status = runner.deliver(message, &RunnerContext::new()).await;
    assert!(status.unwrap().is_handled());
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CustomRequest;

impl WorkflowData for CustomRequest {
    fn data_type() -> DataType {
        DataType::named("custom_request")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CustomResponse;

impl WorkflowData for CustomResponse {
    fn data_type() -> DataType {
        DataType::named("custom_response")
    }
}

/// A question that is a text or a number.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum Either {
    Text(String),
    Number(i64),
}

impl WorkflowData for Either {
    fn data_type() -> DataType {
        DataType::OneOf(vec![String::data_type(), i64::data_type()])
    }
}

mod test_request_info_mixin {
    use super::*;

    #[test]
    fn test_request_info_mixin_initialization() {
        let executor = plain().build().unwrap();
        assert!(!executor.can_answer(&DataType::Any, &DataType::Any));
    }

    #[test]
    fn test_response_handler_decorator_creates_metadata() {
        let build = plain().on_answer(note::<String, i64>(&Log::default()));
        let executor = build.build().unwrap();
        assert!(supports::<String, i64>(&executor));
    }

    #[test]
    fn test_response_handler_with_workflow_context_types() {
        let build =
            plain().on_answer(|_: String, _: i64, _: Context<String, bool>| async { Ok(()) });
        let executor = build.build().unwrap();
        assert_eq!(executor.output_types(), [String::data_type()]);
        assert_eq!(executor.workflow_output_types(), [bool::data_type()]);
    }

    #[test]
    fn test_executor_with_response_handlers() {
        let log = Log::default();
        let build = plain().on_answer(note::<String, i64>(&log));
        let executor = build.on_answer(note::<Dict, bool>(&log)).build().unwrap();
        assert!(supports::<String, i64>(&executor));
        assert!(supports::<Dict, bool>(&executor));
        assert!(!supports::<String, bool>(&executor));
    }

    #[test]
    fn test_executor_without_response_handlers() {
        let executor = plain().build().unwrap();
        assert!(!supports::<String, i64>(&executor));
    }

    #[test]
    fn test_duplicate_response_handlers_raise_error() {
        let log = Log::default();
        let build = plain().on_answer(note::<String, i64>(&log));
        let error = build.on_answer(note::<String, i64>(&log)).build();
        let text = "Duplicate response handler for request type string and response type integer";
        let error = error.unwrap_err();
        assert!(error.message().contains(text), "{error}");
    }

    #[tokio::test]
    async fn test_response_handler_function_callable() {
        let seen = Memory::default();
        let shared = seen.clone();
        let build = plain().on_answer(move |question: String, answer: i64, _: Context| {
            shared.set((question, answer));
            async { Ok(()) }
        });
        let executor = build.build().unwrap();
        answer(&executor, reply("test_request".to_owned(), 42_i64)).await;
        assert_eq!(seen.get(), ("test_request".to_owned(), 42));
    }

    #[test]
    fn test_response_handler_spec_attributes() {
        let build =
            plain().on_answer(|_: String, _: i64, _: Context<String, bool>| async { Ok(()) });
        let executor = build.build().unwrap();
        assert!(supports::<String, i64>(&executor));
        assert_eq!(executor.workflow_output_types(), [bool::data_type()]);
    }

    #[tokio::test]
    async fn test_same_request_type_different_response_types() {
        let log = Log::default();
        let build = plain()
            .on_answer(note::<String, i64>(&log))
            .on_answer(note::<String, bool>(&log))
            .on_answer(note::<String, Dict>(&log));
        let executor = build.build().unwrap();
        let question = || "test".to_owned();
        answer(&executor, reply(question(), Dict::new())).await;
        answer(&executor, reply(question(), true)).await;
        answer(&executor, reply(question(), 42_i64)).await;
        let wanted = [
            "string -> map<any>",
            "string -> boolean",
            "string -> integer",
        ];
        assert_eq!(log.get(), wanted);
    }

    #[tokio::test]
    async fn test_different_request_types_same_response_type() {
        let log = Log::default();
        let build = plain()
            .on_answer(note::<String, i64>(&log))
            .on_answer(note::<Dict, i64>(&log))
            .on_answer(note::<Vec<String>, i64>(&log));
        let executor = build.build().unwrap();
        answer(&executor, reply(vec!["test".to_owned()], 42_i64)).await;
        answer(&executor, reply(Dict::new(), 42_i64)).await;
        answer(&executor, reply("test".to_owned(), 42_i64)).await;
        let wanted = [
            "list<string> -> integer",
            "map<any> -> integer",
            "string -> integer",
        ];
        assert_eq!(log.get(), wanted);
    }

    #[test]
    fn test_complex_type_combinations() {
        let log = Log::default();
        let build = plain()
            .on_answer(note::<CustomRequest, CustomResponse>(&log))
            .on_answer(note::<CustomRequest, String>(&log))
            .on_answer(note::<String, CustomResponse>(&log));
        let executor = build.build().unwrap();
        let text = || "test".to_owned();
        assert!(executor.can_handle(&reply(CustomRequest, CustomResponse)));
        assert!(executor.can_handle(&reply(CustomRequest, text())));
        assert!(executor.can_handle(&reply(text(), CustomResponse)));
        assert!(!executor.can_handle(&reply(text(), text())));
    }

    #[test]
    fn test_handler_key_uniqueness() {
        let log = Log::default();
        let build = plain()
            .on_answer(note::<String, i64>(&log))
            .on_answer(note::<i64, String>(&log))
            .on_answer(note::<String, String>(&log))
            .on_answer(note::<i64, i64>(&log));
        let executor = build.build().unwrap();
        assert!(supports::<String, i64>(&executor));
        assert!(supports::<i64, String>(&executor));
        assert!(supports::<String, String>(&executor));
        assert!(supports::<i64, i64>(&executor));
    }

    #[test]
    fn test_no_false_matches_with_similar_types() {
        let log = Log::default();
        let build = plain().on_answer(note::<String, i64>(&log));
        let build = build.on_answer(note::<Vec<String>, f64>(&log));
        let executor = build.build().unwrap();
        let (text, list) = (|| "test".to_owned(), || vec!["test".to_owned()]);
        assert!(!executor.can_handle(&reply(text(), 3.25)));
        assert!(!executor.can_handle(&reply(list(), 42_i64)));
        assert!(!executor.can_handle(&reply(42_i64, text())));
        assert!(executor.can_handle(&reply(text(), 42_i64)));
        assert!(executor.can_handle(&reply(list(), 3.25)));
    }

    #[test]
    fn test_is_request_supported_with_exact_matches() {
        let log = Log::default();
        let build = plain().on_answer(note::<String, i64>(&log));
        let executor = build.on_answer(note::<Dict, bool>(&log)).build().unwrap();
        assert!(supports::<String, i64>(&executor));
        assert!(supports::<Dict, bool>(&executor));
        assert!(!supports::<i64, String>(&executor));
        assert!(!supports::<Vec<String>, i64>(&executor));
    }

    #[test]
    fn test_is_request_supported_without_handlers() {
        let executor = plain().build().unwrap();
        assert!(!supports::<String, i64>(&executor));
        assert!(!supports::<Dict, bool>(&executor));
        assert!(!supports::<i64, String>(&executor));
    }

    #[test]
    fn test_is_request_supported_with_compatible_types() {
        let build = plain().on_answer(note::<Either, Value>(&Log::default()));
        let executor = build.build().unwrap();
        assert!(supports::<String, CustomResponse>(&executor));
        assert!(supports::<i64, String>(&executor));
        assert!(!supports::<bool, String>(&executor));
    }

    #[test]
    fn test_is_request_supported_with_multiple_handlers() {
        let log = Log::default();
        let build = plain()
            .on_answer(note::<String, i64>(&log))
            .on_answer(note::<String, bool>(&log))
            .on_answer(note::<Dict, String>(&log))
            .on_answer(note::<Vec<String>, f64>(&log));
        let executor = build.build().unwrap();
        assert!(supports::<String, i64>(&executor));
        assert!(supports::<String, bool>(&executor));
        assert!(supports::<Dict, String>(&executor));
        assert!(supports::<Vec<String>, f64>(&executor));
        assert!(!supports::<String, f64>(&executor));
        assert!(!supports::<i64, String>(&executor));
        assert!(!supports::<Dict, i64>(&executor));
        assert!(!supports::<Vec<String>, bool>(&executor));
    }

    #[test]
    fn test_is_request_supported_with_complex_types() {
        let log = Log::default();
        let build = plain().on_answer(note::<Dict, Vec<i64>>(&log));
        let build = build.on_answer(note::<Vec<String>, BTreeMap<String, bool>>(&log));
        let executor = build.build().unwrap();
        assert!(supports::<Dict, Vec<i64>>(&executor));
        assert!(supports::<Vec<String>, BTreeMap<String, bool>>(&executor));
        assert!(!supports::<Dict, Vec<String>>(&executor));
        assert!(!supports::<Vec<i64>, BTreeMap<String, bool>>(&executor));
    }
}

mod test_response_handler_explicit_types {
    use super::*;

    /// The types are written at the call, and the handler itself takes everything.
    fn typed<Q: WorkflowData, A: WorkflowData>(log: &Log) -> Executor {
        plain().on_answer(note::<Q, A>(log)).build().unwrap()
    }

    #[test]
    fn test_response_handler_with_explicit_types() {
        let executor = typed::<String, i64>(&Log::default());
        assert!(supports::<String, i64>(&executor));
        assert!(!supports::<i64, String>(&executor));
    }

    #[test]
    fn test_response_handler_with_explicit_output_types() {
        let build = plain().on_answer::<String, i64, bool, f64, _, _>(|_, _, _| async { Ok(()) });
        let executor = build.build().unwrap();
        assert!(supports::<String, i64>(&executor));
        assert_eq!(executor.output_types(), [bool::data_type()]);
        assert_eq!(executor.workflow_output_types(), [f64::data_type()]);
    }

    #[test]
    fn test_response_handler_with_union_types() {
        let executor = typed::<Either, Either>(&Log::default());
        for message in [
            reply("text".to_owned(), 1_i64),
            reply(1_i64, "text".to_owned()),
        ] {
            assert!(executor.can_handle(&message));
        }
        assert!(!supports::<bool, String>(&executor));
    }

    #[test]
    fn test_executor_with_explicit_response_handlers() {
        let build = plain().on_answer::<String, i64, bool, (), _, _>(|_, _, _| async { Ok(()) });
        let executor = build.build().unwrap();
        assert!(supports::<String, i64>(&executor));
        assert_eq!(executor.output_types(), [bool::data_type()]);
    }

    #[tokio::test]
    async fn test_response_handler_explicit_callable() {
        let log = Log::default();
        let executor = typed::<Value, Value>(&log);
        answer(&executor, reply("test_request".to_owned(), 42_i64)).await;
        assert_eq!(log.get(), ["any -> any"]);
    }

    #[test]
    fn test_mixed_introspection_and_explicit_handlers() {
        let build = plain()
            .on_answer(|_: String, _: i64, _: Context<String>| async { Ok(()) })
            .on_answer::<Dict, bool, (), (), _, _>(|_, _, _| async { Ok(()) });
        let executor = build.build().unwrap();
        assert!(supports::<String, i64>(&executor));
        assert!(supports::<Dict, bool>(&executor));
    }
}
