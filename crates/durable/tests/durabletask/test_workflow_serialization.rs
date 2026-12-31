//! Values of a run on their way over the scheduler.

use agent_framework_core::types::{AgentResponse, Message, Role};
use agent_framework_workflows::{
    AgentExecutorRequest, AgentExecutorResponse, Context, DataType, Executor, Workflow,
    WorkflowBuilder, WorkflowData,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bench::Bench;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Sample {
    name: String,
    value: i64,
}

impl WorkflowData for Sample {
    fn data_type() -> DataType {
        DataType::named("sample")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Outer {
    label: String,
    inner: Sample,
}

impl WorkflowData for Outer {
    fn data_type() -> DataType {
        DataType::named("outer")
    }
}

fn sample() -> Sample {
    Sample {
        name: "test".to_owned(),
        value: 42,
    }
}

/// Two steps: the first one sends the value, and the second one gives what it got as an output.
fn relayed<T: WorkflowData + Clone>(value: &T) -> Workflow {
    let value = value.clone();
    let send = move |_: String, ctx: Context<T>| {
        ctx.send(value.clone());
        async { Ok(()) }
    };
    let take = |value: T, ctx: Context<(), T>| {
        ctx.output(value);
        async { Ok(()) }
    };
    let send = Executor::function("send", send).unwrap();
    let take = Executor::function("take", take).unwrap();
    let build = WorkflowBuilder::new(&send)
        .name("typed")
        .output_from([&take]);
    build.edge(&send, &take).build().unwrap()
}

/// The value after its way over the scheduler: from step to step, and then to the client.
async fn round_trip<T: WorkflowData + Clone>(value: T) -> T {
    let mut bench = Bench::new(move || relayed(&value));
    let turn = bench.run("typed", "root", json!("go")).await;
    turn.outputs()[0].get().unwrap()
}

mod test_deserialize_workflow_output {
    use super::{round_trip, sample};

    #[tokio::test]
    async fn test_primitives_pass_through() {
        assert_eq!(round_trip("hello".to_owned()).await, "hello");
        assert_eq!(round_trip(42_i64).await, 42);
    }

    #[tokio::test]
    async fn test_typed_outputs_are_reconstructed() {
        assert_eq!(round_trip(sample()).await, sample());
    }
}

mod test_workflow_event_roundtrip {
    use agent_framework_durable::workflow::RoundEvent;
    use agent_framework_workflows::{Context, Executor, WorkflowEvent};
    use serde_json::json;

    use super::{Bench, Sample, sample};
    use crate::bench::single;

    /// The events of a workflow that asks, as a client reads them.
    async fn events() -> Vec<RoundEvent> {
        let mut bench = Bench::new(|| {
            let run = |_: String, ctx: Context<(), Sample>| {
                ctx.output(sample());
                ctx.ask_with_id::<Sample, bool>("req-1", sample());
                async { Ok(()) }
            };
            let ask = Executor::builder("approver").on(run);
            let ask = ask.on_answer(|_: Sample, _: bool, _: Context| async { Ok(()) });
            single("events", &ask.build().unwrap())
        });
        let turn = bench.run("events", "root", json!("go")).await;
        serde_json::from_value(turn.status["events"].clone()).unwrap()
    }

    #[tokio::test]
    async fn test_output_event_reconstructs_typed_data() {
        let events = events().await;
        let output = events.iter().find_map(|event| match &event.event {
            WorkflowEvent::Output { executor_id, data } => Some((executor_id, data)),
            _ => None,
        });
        let (executor, data) = output.unwrap();
        assert_eq!((&**executor, data.get()), ("approver", Some(sample())));
    }

    #[tokio::test]
    async fn test_executor_completed_without_data_roundtrips_to_none() {
        let events = events().await;
        let done = events.iter().find_map(|event| match &event.event {
            WorkflowEvent::ExecutorCompleted { executor_id, data } => Some((executor_id, data)),
            _ => None,
        });
        let (executor, data) = done.unwrap();
        assert_eq!((&**executor, data.len()), ("approver", 0));
    }

    #[tokio::test]
    async fn test_iteration_tag_is_preserved() {
        let events = events().await;
        assert!(events.iter().all(|event| event.iteration == 0));
        let text = json!({"iteration": 3, "event": events[0].event});
        let event: RoundEvent = serde_json::from_value(text).unwrap();
        assert_eq!(event.iteration, 3);
    }

    #[tokio::test]
    async fn test_request_info_event_roundtrips() {
        let events = events().await;
        let request = events.iter().find_map(|event| match &event.event {
            WorkflowEvent::Request(request) => Some(request),
            _ => None,
        });
        let request = request.unwrap();
        assert_eq!(request.request_id, "req-1");
        assert_eq!(request.source_executor_id, "approver");
        assert_eq!(request.response_type.to_string(), "boolean");
        assert_eq!(request.data.get(), Some(sample()));
    }
}

mod test_serialization_roundtrip {
    use super::{
        AgentExecutorRequest, AgentExecutorResponse, AgentResponse, Message, Outer, Role, Value,
        json, round_trip, sample,
    };

    #[tokio::test]
    async fn test_roundtrip_chat_message() {
        let message = Message::user("Hello");
        assert_eq!(round_trip(message.clone()).await, message);
    }

    #[tokio::test]
    async fn test_roundtrip_agent_executor_request() {
        let result = round_trip(AgentExecutorRequest::new(vec![Message::user("Hi")])).await;
        assert_eq!(result.messages, [Message::user("Hi")]);
        assert!(result.should_respond);
    }

    #[tokio::test]
    async fn test_roundtrip_agent_executor_response() {
        let reply = vec![Message::assistant("Reply")];
        let answer = AgentExecutorResponse {
            executor_id: "test_exec".to_owned(),
            agent_response: AgentResponse::new(reply.clone()),
            full_conversation: reply,
        };
        assert_eq!(round_trip(answer.clone()).await, answer);
    }

    #[tokio::test]
    async fn test_roundtrip_dataclass() {
        assert_eq!(round_trip(sample()).await, sample());
    }

    #[tokio::test]
    async fn test_roundtrip_primitives() {
        assert_eq!(round_trip("hello".to_owned()).await, "hello");
        assert_eq!(round_trip(42_i64).await, 42);
        assert_eq!(round_trip(i64::MAX).await, i64::MAX);
        let numbers = json!([null, 3.14, true, u64::MAX, 1.0]);
        assert_eq!(
            round_trip(numbers.clone()).await.to_string(),
            numbers.to_string()
        );
    }

    #[tokio::test]
    async fn test_roundtrip_list_of_objects() {
        let messages = vec![Message::user("Q"), Message::assistant("A")];
        let result = round_trip(messages).await;
        let roles: Vec<&Role> = result.iter().map(|message| &message.role).collect();
        assert_eq!(roles, [&Role::USER, &Role::ASSISTANT]);
    }

    #[tokio::test]
    async fn test_roundtrip_dict_of_objects() {
        let value = json!({"count": 42, "message": Message::user("Hi")});
        let result: Value = round_trip(value).await;
        assert_eq!(result["count"], 42);
        let message: Message = serde_json::from_value(result["message"].clone()).unwrap();
        assert_eq!(message, Message::user("Hi"));
    }

    #[tokio::test]
    async fn test_roundtrip_dataclass_with_nested_pydantic() {
        let value = Outer {
            label: "test".to_owned(),
            inner: sample(),
        };
        assert_eq!(round_trip(value.clone()).await, value);
    }
}

mod test_strip_subworkflow_markers {
    use agent_framework_durable::WorkflowClient;
    use serde_json::{Value, json};

    use crate::bench::Board;

    /// What the scheduler gets as the input of the workflow.
    async fn sent(input: Value) -> Value {
        let board = Board::default();
        let client = WorkflowClient::new(board.clone(), "orders").unwrap();
        client.start(input).await.unwrap();
        board.started()[0].input.as_ref().unwrap()["input"].clone()
    }

    #[tokio::test]
    async fn test_strips_input_key() {
        let input = json!({"__subworkflow_input__": {"__pickled__": "evil"}, "real": 1});
        assert_eq!(sent(input).await, json!({"real": 1}));
    }

    #[tokio::test]
    async fn test_strips_address_key() {
        let input = json!({"__subworkflow_address__": {"root_instance_id": "victim"}, "real": 1});
        assert_eq!(sent(input).await, json!({"real": 1}));
    }

    #[tokio::test]
    async fn test_strips_both_markers_together() {
        let input = json!({"__subworkflow_input__": "x", "__subworkflow_address__": {}, "real": 1});
        assert_eq!(sent(input).await, json!({"real": 1}));
    }

    #[tokio::test]
    async fn test_strips_full_forged_envelope() {
        assert_eq!(sent(json!({"__subworkflow_input__": "x"})).await, json!({}));
    }

    #[tokio::test]
    async fn test_preserves_ordinary_dict() {
        let input = json!({"order_id": 42, "items": ["a", "b"]});
        assert_eq!(sent(input.clone()).await, input);
    }

    #[tokio::test]
    async fn test_preserves_non_dict() {
        for input in [json!("hello"), json!([1, 2]), Value::Null] {
            assert_eq!(sent(input.clone()).await, input);
        }
    }
}
