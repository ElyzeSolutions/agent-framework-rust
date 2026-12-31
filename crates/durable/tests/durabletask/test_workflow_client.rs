//! The client of a workflow.

use std::time::Duration;

use agent_framework_core::types::ErrorKind;
use agent_framework_durable::backend::{RunFailure, RunPhase};
use agent_framework_durable::client::Polling;
use agent_framework_durable::names::{answer_event_name, public_request_id};
use agent_framework_durable::{AddressVersion, WorkflowClient};
use serde_json::{Value, json};

use crate::bench::{Board, open, state};

fn orders(board: &Board) -> WorkflowClient {
    named(board, "orders")
}

fn named(board: &Board, workflow: &str) -> WorkflowClient {
    let client = WorkflowClient::new(board.clone(), workflow).unwrap();
    client.with_polling(Polling::every(Duration::from_millis(1), 3))
}

fn wrapped(input: &Value) -> Value {
    json!({"_durable_workflow_version": 2, "input": input})
}

/// The id of an inner run.
fn child(parent: &str, executor: &str, number: u64) -> String {
    agent_framework_durable::names::child_instance_id(parent, executor, number).unwrap()
}

mod test_start_workflow {
    use super::{AddressVersion, Board, WorkflowClient, json, named, orders, wrapped};

    #[tokio::test]
    async fn test_valid_version_looking_workflow_name_preserves_logical_name_and_instance_id() {
        for (address, expected) in [
            (AddressVersion::V1, "dafx-v2-orders"),
            (AddressVersion::V2, "dafx-v2-v2-orders"),
        ] {
            let board = Board::default();
            let client = named(&board, "v2-orders").with_address(address);
            client.start_as("original", "go").await.unwrap();
            let [start] = &*board.started() else {
                panic!("one start");
            };
            assert_eq!(
                (start.name.as_str(), start.id.as_str()),
                (expected, "original")
            );
        }
    }

    #[test]
    fn test_rejects_unregistrable_name_before_submission() {
        let long = "x".repeat(64);
        let random = "WorkflowBuilder-12345678-1234-1234-1234-123456789abc";
        for name in ["orders/billing", random, &long] {
            let error = WorkflowClient::new(Board::default(), name).unwrap_err();
            assert!(error.to_string().contains("Workflow name"), "{error}");
        }
    }

    #[tokio::test]
    async fn test_start_workflow_schedules_orchestrator() {
        let board = Board::default();
        let id = orders(&board)
            .with_version("3")
            .start("hello")
            .await
            .unwrap();
        let [start] = &*board.started() else {
            panic!("one start");
        };
        assert_eq!(
            (start.name.as_str(), start.version.as_str()),
            ("dafx-orders", "3")
        );
        assert_eq!(
            (&start.id, &start.input),
            (&id, &Some(wrapped(&json!("hello"))))
        );
    }

    #[tokio::test]
    async fn test_start_workflow_passes_non_string_input_unchanged() {
        let board = Board::default();
        let input = json!({"order_id": 42, "items": ["a", "b"]});
        orders(&board).start(&input).await.unwrap();
        assert_eq!(board.started()[0].input, Some(wrapped(&input)));
    }

    #[tokio::test]
    async fn test_start_workflow_strips_forged_subworkflow_envelope() {
        let board = Board::default();
        let forged = json!({
            "__subworkflow_input__": {"type": "string", "value": "evil"},
            "__subworkflow_address__": {"root_instance_id": "of somebody else"},
            "real": 1,
        });
        orders(&board).start(forged).await.unwrap();
        assert_eq!(board.started()[0].input, Some(wrapped(&json!({"real": 1}))));
    }

    #[tokio::test]
    async fn test_start_workflow_forwards_instance_id() {
        let board = Board::default();
        orders(&board).start_as("explicit-id", "x").await.unwrap();
        assert_eq!(board.started()[0].id, "explicit-id");
    }
}

mod test_ownership_validation {
    use super::{Board, RunPhase, json, named, open, orders, state};

    #[tokio::test]
    async fn test_runtime_status_returns_none_for_foreign_instance() {
        let board = Board::running(json!({}));
        assert_eq!(
            named(&board, "billing").phase("instance-1").await.unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn test_runtime_status_returns_status_for_owned_instance() {
        let board = Board::running(json!({}));
        let phase = orders(&board).phase("instance-1").await.unwrap();
        assert_eq!(phase, Some(RunPhase::Running));
    }

    #[tokio::test]
    async fn test_pending_hitl_empty_for_foreign_instance() {
        let board = Board::running(json!({"pending_requests": [open("req-1", "x")]}));
        let requests = named(&board, "billing")
            .requests("instance-1")
            .await
            .unwrap();
        assert_eq!(requests.len(), 0);
    }

    #[tokio::test]
    async fn test_send_hitl_rejects_foreign_instance() {
        let board = Board::running(json!({"pending_requests": [open("req-1", "x")]}));
        let client = named(&board, "billing");
        let error = client
            .answer("instance-1", "req-1", true)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("does not belong"), "{error}");
        let error = client.terminate("instance-1").await.unwrap_err();
        assert!(error.to_string().contains("does not belong"), "{error}");
        assert_eq!((board.raised().len(), board.ended().len()), (0, 0));
        // An instance that is not there gives the same text. So nobody learns which ids are in use.
        let unknown = client
            .answer("instance-2", "req-1", true)
            .await
            .unwrap_err();
        assert_eq!(unknown.to_string().replace('2', "1"), error.to_string());
    }

    #[tokio::test]
    async fn test_send_hitl_allows_owned_instance() {
        // The scheduler compares names without case.
        let mut state = state(
            "instance-1",
            RunPhase::Running,
            json!({"pending_requests": [open("req-1", "gate")]}),
        );
        state.name = "DAFX-Orders".into();
        let board = Board::showing([state]);
        orders(&board)
            .answer("instance-1", "req-1", true)
            .await
            .unwrap();
        assert_eq!(board.raised().len(), 1);
    }
}

mod test_await_workflow_output {
    use super::{Board, ErrorKind, RunFailure, RunPhase, Value, json, named, orders, state};

    fn done(output: Option<Value>) -> Board {
        let mut state = state("instance-1", RunPhase::Completed, json!({}));
        state.output = output;
        Board::showing([state])
    }

    #[tokio::test]
    async fn test_returns_deserialized_output_on_completion() {
        let board = done(Some(json!([{"type": "string", "value": "result"}])));
        let outputs = orders(&board).outputs("instance-1").await.unwrap();
        assert_eq!(outputs.len(), 1);
        assert_eq!(outputs[0].get::<String>().unwrap(), "result");
    }

    #[tokio::test]
    async fn test_returns_none_when_no_output() {
        let outputs = orders(&done(None)).outputs("instance-1").await.unwrap();
        assert_eq!(outputs.len(), 0);
    }

    #[tokio::test]
    async fn test_raises_timeout_when_not_completed() {
        let board = Board::running(json!({}));
        let error = orders(&board).outputs("instance-1").await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::TimedOut);
        assert!(error.to_string().contains("did not complete"), "{error}");
    }

    #[tokio::test]
    async fn test_unscoped_client_requires_name_even_for_generated_name() {
        // A client always has a name, and it reads nothing of another workflow.
        let board = done(Some(
            json!([{"type": "string", "value": "of somebody else"}]),
        ));
        let error = named(&board, "billing")
            .outputs("instance-1")
            .await
            .unwrap_err();
        assert!(error.to_string().contains("does not belong"), "{error}");
        assert!(!error.to_string().contains("somebody else"), "{error}");
    }

    #[tokio::test]
    async fn test_raises_runtime_error_on_failed_status() {
        for (phase, name) in [
            (RunPhase::Failed, "Failed"),
            (RunPhase::Terminated, "Terminated"),
        ] {
            let mut state = state("instance-1", phase, json!({}));
            state.failure = Some(RunFailure {
                kind: "Error".into(),
                message: "boom".into(),
            });
            let error = orders(&Board::showing([state])).outputs("instance-1").await;
            let error = error.unwrap_err().to_string();
            assert!(error.contains(&format!("status {name}: boom")), "{error}");
        }
    }
}

mod test_get_runtime_status {
    use super::{Board, RunPhase, json, orders};

    #[tokio::test]
    async fn test_returns_status_name() {
        let phase = orders(&Board::running(json!({}))).phase("instance-1").await;
        assert_eq!(phase.unwrap(), Some(RunPhase::Running));
    }

    #[tokio::test]
    async fn test_returns_none_when_no_state() {
        assert_eq!(
            orders(&Board::default()).phase("instance-1").await.unwrap(),
            None
        );
    }
}

mod test_get_pending_hitl_requests {
    use super::{Board, Value, json, open, orders};

    async fn count(status: Value) -> usize {
        let board = Board::running(status);
        orders(&board).requests("instance-1").await.unwrap().len()
    }

    #[tokio::test]
    async fn test_returns_empty_when_no_state() {
        let requests = orders(&Board::default())
            .requests("instance-1")
            .await
            .unwrap();
        assert_eq!(requests.len(), 0);
    }

    #[tokio::test]
    async fn test_returns_empty_when_status_blank() {
        assert_eq!(count(Value::Null).await, 0);
        assert_eq!(count(json!("")).await, 0);
    }

    #[tokio::test]
    async fn test_parses_pending_requests() {
        let board = Board::running(json!({"pending_requests": [open("req-1", "approver")]}));
        let requests = orders(&board).requests("instance-1").await.unwrap();
        assert_eq!(
            serde_json::to_value(&requests).unwrap(),
            json!([open("req-1", "approver")])
        );
    }

    #[tokio::test]
    async fn test_ignores_non_dict_entries() {
        assert_eq!(
            count(json!({"pending_requests": ["not-a-request"]})).await,
            0
        );
    }

    #[tokio::test]
    async fn test_returns_empty_when_pending_not_dict() {
        assert_eq!(count(json!({"pending_requests": "unexpected"})).await, 0);
    }
}

mod test_send_hitl_response {
    use super::{Board, json, open, orders};

    #[tokio::test]
    async fn test_raises_orchestration_event_with_request_id() {
        let board = Board::running(json!({"pending_requests": [open("req-1", "gate")]}));
        let answer = json!({"approved": true});
        orders(&board)
            .answer("instance-1", "req-1", &answer)
            .await
            .unwrap();
        assert_eq!(
            board.raised(),
            [("instance-1".to_owned(), "req-1".to_owned(), answer)]
        );
    }
}

mod test_stream_workflow {
    use agent_framework_core::types::Result;
    use agent_framework_durable::workflow::RoundEvent;
    use agent_framework_workflows::WorkflowEvent;
    use futures_util::{StreamExt as _, TryStreamExt as _};

    use super::{Board, RunPhase, Value, json, orders, state};

    fn event(kind: &str, executor: &str, data: &Value) -> Value {
        json!({
            "iteration": 0,
            "event": {"type": kind, "executor_id": executor, "data": data},
        })
    }

    fn showing(states: &[(RunPhase, &[Value])]) -> Board {
        let states = states.iter();
        Board::showing(states.map(|(phase, events)| {
            state(
                "instance-1",
                *phase,
                json!({"state": "running", "events": events}),
            )
        }))
    }

    async fn all(board: &Board) -> Result<Vec<RoundEvent>> {
        orders(board).stream("instance-1").try_collect().await
    }

    fn kinds(events: &[RoundEvent]) -> Vec<Value> {
        let events = events
            .iter()
            .map(|one| serde_json::to_value(&one.event).unwrap());
        events.map(|event| event["type"].clone()).collect()
    }

    #[tokio::test]
    async fn test_streams_events_in_order_until_terminal() {
        let null = json!({"type": "null", "value": null});
        let (first, second) = (
            event("executor_invoked", "a", &null),
            event("executor_completed", "a", &json!([])),
        );
        let board = showing(&[
            (RunPhase::Running, std::slice::from_ref(&first)),
            (RunPhase::Running, &[first.clone(), second.clone()]),
            (RunPhase::Completed, &[first.clone(), second]),
        ]);
        let events = all(&board).await.unwrap();
        assert_eq!(kinds(&events), ["executor_invoked", "executor_completed"]);
        assert_eq!(board.looks(), 3);
    }

    #[tokio::test]
    async fn test_terminal_with_no_status_yields_nothing() {
        let board = Board::showing([state("instance-1", RunPhase::Completed, Value::Null)]);
        assert_eq!(all(&board).await.unwrap().len(), 0);
    }

    #[tokio::test]
    async fn test_streams_typed_event_data_roundtrip() {
        let output = event(
            "output",
            "processor",
            &json!({"type": "integer", "value": 7}),
        );
        let board = showing(&[
            (RunPhase::Running, std::slice::from_ref(&output)),
            (RunPhase::Completed, std::slice::from_ref(&output)),
        ]);
        let [
            RoundEvent {
                event: WorkflowEvent::Output { executor_id, data },
                ..
            },
        ] = &*all(&board).await.unwrap()
        else {
            panic!("one output");
        };
        assert_eq!((&**executor_id, data.get::<i64>()), ("processor", Some(7)));
    }

    #[tokio::test]
    async fn test_stream_rechecks_workflow_name_before_decoding_each_poll() {
        let null = json!({"type": "null", "value": null});
        let first = event("executor_invoked", "first", &null);
        let mut other = state(
            "instance-1",
            RunPhase::Completed,
            json!({"events": [first]}),
        );
        other.name = "dafx-other".into();
        let status = json!({"events": [first]});
        let board = Board::showing([state("instance-1", RunPhase::Running, status), other]);
        let events: Vec<Result<RoundEvent>> = orders(&board).stream("instance-1").collect().await;
        let [Ok(_), Err(error)] = &*events else {
            panic!("one event and one error: {events:?}");
        };
        assert!(
            error
                .to_string()
                .contains("does not belong to the targeted workflow")
        );
        assert_eq!(board.looks(), 2);
    }
}

mod test_run_workflow {
    use std::sync::Arc;

    use agent_framework_durable::Tasks;
    use agent_framework_durable::backend::MemoryHub;
    use agent_framework_durable::{DurableWorkflow, Worker, WorkflowClient};

    use crate::bench::{pass, relay, sink};
    use agent_framework_testkit::in_time;
    use agent_framework_workflows::{DataValue, WorkflowBuilder};

    #[tokio::test]
    async fn test_waits_and_returns_output_by_default() {
        let mut tasks = Tasks::new();
        let make = || {
            let (first, second, end) = (pass("first"), relay("second"), sink("end"));
            let build = WorkflowBuilder::new(&first)
                .name("orders")
                .output_from([&end]);
            build.chain([&first, &second, &end]).build()
        };
        DurableWorkflow::new(make)
            .unwrap()
            .register(&mut tasks)
            .unwrap();
        let hub = MemoryHub::new();
        let worker = Worker::default()
            .start_in_memory(&hub, Arc::new(tasks))
            .unwrap();
        let client = WorkflowClient::new(hub, "orders").unwrap();
        let outputs = in_time(client.run("hello")).await.unwrap();
        let texts: Vec<String> = outputs.iter().filter_map(DataValue::get).collect();
        assert_eq!(texts, ["hello>second"]);
        worker.stop().await.unwrap();
    }

    #[tokio::test]
    async fn test_no_wait_returns_instance_id_without_awaiting() {
        let board = super::Board::default();
        let id = super::orders(&board).start("hello").await.unwrap();
        assert_eq!((board.started()[0].id.clone(), board.looks()), (id, 0));
    }
}

mod test_subworkflow_hitl {
    use super::{Board, Value, answer_event_name, child, json, open, orders, public_request_id};

    fn waiting(request: &str) -> Value {
        json!({"state": "waiting_for_human_input", "pending_requests": [open(request, "inner")]})
    }

    fn inside(executor: &str, runs: &[String]) -> Value {
        let runs = runs.iter().enumerate();
        let runs: serde_json::Map<String, Value> = runs
            .map(|(number, id)| (number.to_string(), id.as_str().into()))
            .collect();
        json!({"state": "running", "subworkflows": {executor: runs}})
    }

    /// `parent` with one run inside that has this request.
    fn one(request: &str) -> (Board, String) {
        let below = child("parent", "sub", 0);
        let board = Board::family([
            (
                "parent".into(),
                None,
                inside("sub", std::slice::from_ref(&below)),
            ),
            (below.clone(), Some("parent".into()), waiting(request)),
        ]);
        (board, below)
    }

    /// `parent`, `mid` and `leaf` inside of each other.
    fn deep() -> (Board, String) {
        let middle = child("parent", "mid", 0);
        let leaf = child(&middle, "leaf", 0);
        let board = Board::family([
            (
                "parent".into(),
                None,
                inside("mid", std::slice::from_ref(&middle)),
            ),
            (
                middle.clone(),
                Some("parent".into()),
                inside("leaf", std::slice::from_ref(&leaf)),
            ),
            (leaf.clone(), Some(middle), waiting("deep")),
        ]);
        (board, leaf)
    }

    async fn ids(board: &Board) -> Vec<String> {
        let requests = orders(board).requests("parent").await.unwrap();
        requests
            .into_iter()
            .map(|request| request.request_id)
            .collect()
    }

    #[tokio::test]
    async fn test_collects_nested_request_with_qualified_id() {
        assert_eq!(ids(&one("req-9").0).await, ["sub~0~req-9"]);
    }

    #[tokio::test]
    async fn test_collects_parent_and_nested_requests_together() {
        let below = child("parent", "sub", 0);
        let mut status = inside("sub", std::slice::from_ref(&below));
        status["pending_requests"] = json!([open("top-1", "outer")]);
        let board = Board::family([
            ("parent".into(), None, status),
            (below, Some("parent".into()), waiting("inner-1")),
        ]);
        assert_eq!(ids(&board).await, ["top-1", "sub~0~inner-1"]);
    }

    #[tokio::test]
    async fn test_collects_deeply_nested_request_with_full_path() {
        assert_eq!(ids(&deep().0).await, ["mid~0~leaf~0~deep"]);
    }

    #[tokio::test]
    async fn test_send_qualified_response_routes_to_child_instance() {
        let (board, below) = one("req-9");
        orders(&board)
            .answer("parent", "sub~0~req-9", true)
            .await
            .unwrap();
        assert_eq!(board.raised(), [(below, "req-9".to_owned(), json!(true))]);
    }

    #[tokio::test]
    async fn test_send_deeply_qualified_response_routes_to_leaf() {
        let (board, leaf) = deep();
        orders(&board)
            .answer("parent", "mid~0~leaf~0~deep", 1)
            .await
            .unwrap();
        assert_eq!(board.raised(), [(leaf, "deep".to_owned(), json!(1))]);
    }

    #[tokio::test]
    async fn test_send_qualified_response_unknown_subworkflow_raises() {
        let board = Board::family([("parent".into(), None, json!({"state": "running"}))]);
        let error = orders(&board)
            .answer("parent", "sub~0~req-9", true)
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("No active sub-workflow"),
            "{error}"
        );
        assert_eq!(board.raised().len(), 0);
    }

    #[tokio::test]
    async fn test_unqualified_response_still_targets_named_instance() {
        let board = Board::family([("parent".into(), None, waiting("req-1"))]);
        orders(&board)
            .answer("parent", "req-1", true)
            .await
            .unwrap();
        assert_eq!(board.raised()[0].0, "parent");
    }

    #[tokio::test]
    async fn test_multiple_children_of_one_executor_stay_addressable() {
        let runs = [child("parent", "sub", 0), child("parent", "sub", 1)];
        let above = Some("parent".to_owned());
        let board = Board::family([
            ("parent".into(), None, inside("sub", &runs)),
            (runs[0].clone(), above.clone(), waiting("r1")),
            (runs[1].clone(), above, waiting("r2")),
        ]);
        assert_eq!(ids(&board).await, ["sub~0~r1", "sub~1~r2"]);
        orders(&board)
            .answer("parent", "sub~1~r2", 1)
            .await
            .unwrap();
        assert_eq!(
            board.raised(),
            [(runs[1].clone(), "r2".to_owned(), json!(1))]
        );
    }

    #[tokio::test]
    async fn test_nested_leaf_request_id_with_double_colon_round_trips() {
        let (board, below) = one("auto::0");
        assert_eq!(ids(&board).await, ["sub~0~auto::0"]);
        orders(&board)
            .answer("parent", "sub~0~auto::0", 1)
            .await
            .unwrap();
        assert_eq!(board.raised(), [(below, "auto::0".to_owned(), json!(1))]);
    }

    #[tokio::test]
    async fn test_top_level_auto_request_id_is_not_treated_as_nested() {
        for id in ["auto::0", "looks~0~like a path"] {
            let id = &*public_request_id(id);
            let board = Board::family([("parent".into(), None, waiting(id))]);
            orders(&board).answer("parent", id, true).await.unwrap();
            assert_eq!(
                board.raised(),
                [("parent".to_owned(), answer_event_name(id), json!(true))]
            );
        }
    }
}
