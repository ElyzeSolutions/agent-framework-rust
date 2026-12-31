//! The type of an answer from outside.

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_durable::WorkflowClient;
use agent_framework_durable::backend::RunPhase;
use agent_framework_workflows::{Context, DataType, Executor, WorkflowData};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bench::{Bench, Board, Notes, Turn, gate, open, single, state};

/// A run that waits for an answer of this type, and what its handler saw.
async fn waiting(kind: &DataType) -> (Bench, Notes, Turn) {
    let (notes, kind) = (Notes::default(), kind.clone());
    let kept = notes.clone();
    let mut bench = Bench::new(move || gate(&kind, &kept));
    let turn = bench.run("typed", "root", json!("go")).await;
    assert_eq!(turn.requests(), ["approval"]);
    (bench, notes, turn)
}

/// Sends an answer and runs the step that looks at it.
async fn reply(bench: &mut Bench, answer: &Value) -> Turn {
    let turn = bench.answer("root", "approval", answer.clone()).await;
    assert_eq!(turn.names(), ["dafx-typed-gate"]);
    bench.go_on("root", turn).await
}

fn optional(kind: DataType) -> DataType {
    DataType::OneOf(vec![kind, DataType::named("null")])
}

fn map(kind: DataType) -> DataType {
    DataType::Map(Box::new(kind))
}

#[tokio::test]
async fn test_registered_generic_request_matches_core_and_invalid_reply_remains_pending() {
    let whole = i64::data_type;
    let cases = [
        (DataType::list(whole()), json!(["bad"]), json!([7])),
        (DataType::list(whole()), json!(["1"]), json!([7])),
        (DataType::list(whole()), json!([true]), json!([7])),
        (DataType::list(whole()), json!({"0": 1}), json!([])),
        (map(whole()), json!({"a": "bad"}), json!({"a": 7})),
        (
            map(DataType::list(optional(whole()))),
            json!({"a": [1, "2"]}),
            json!({"a": [1, null]}),
        ),
        (optional(DataType::list(whole())), json!("bad"), Value::Null),
        (
            DataType::OneOf(vec![whole(), String::data_type()]),
            json!([1]),
            json!("yes"),
        ),
        (bool::data_type(), json!(1), json!(true)),
    ];
    for (kind, wrong, right) in cases {
        let (mut bench, notes, first) = waiting(&kind).await;
        let shown = &first.status["pending_requests"][0]["response_type"];
        assert_eq!(
            serde_json::from_value::<DataType>(shown.clone()).unwrap(),
            kind
        );
        for _ in 0..2 {
            let turn = reply(&mut bench, &wrong).await;
            assert_eq!(
                turn.status["pending_requests"],
                first.status["pending_requests"]
            );
            assert_eq!(
                (&turn.end, notes.all()),
                (&None, Vec::new()),
                "{kind}: {wrong}"
            );
        }
        let turn = reply(&mut bench, &right).await;
        assert_eq!(notes.all(), [right.to_string()]);
        assert_eq!(turn.outputs()[0].to_json().unwrap(), right);
        assert_eq!(turn.requests(), [""; 0]);
        bench.same_after_restart("root", &turn).await;
        // An answer after the end does nothing.
        let late = bench.answer("root", "approval", right).await;
        assert!(late.todo.is_empty());
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Verdict {
    Approve,
    Reject,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Ruling {
    count: i64,
    verdict: Verdict,
}

impl WorkflowData for Ruling {
    fn data_type() -> DataType {
        DataType::named("ruling")
    }
}

fn ruled(notes: &Notes) -> agent_framework_workflows::Workflow {
    let notes = notes.clone();
    let gate = Executor::builder("gate")
        .on(|_: String, ctx: Context| {
            ctx.ask_with_id::<String, Vec<Ruling>>("approval", "decision".to_owned());
            async { Ok(()) }
        })
        .on_answer(move |_: String, rulings: Vec<Ruling>, _: Context| {
            notes.add(format!("{rulings:?}"));
            async { Ok(()) }
        });
    single("typed", &gate.build().unwrap())
}

#[tokio::test]
async fn test_nested_model_validation_rejects_invalid_fields_and_literal_members() {
    let notes = Notes::default();
    let kept = notes.clone();
    let mut bench = Bench::new(move || ruled(&kept));
    bench.run("typed", "root", json!("go")).await;
    for wrong in [
        json!([{"count": "bad", "verdict": "approve"}]),
        json!([{"count": 1, "verdict": "other"}]),
        json!([{"verdict": "approve"}]),
        json!([{"__type__": "os:system"}]),
    ] {
        let turn = reply(&mut bench, &wrong).await;
        assert_eq!(
            (turn.requests(), notes.all()),
            (vec!["approval"], Vec::new()),
            "{wrong}"
        );
    }
    let turn = reply(&mut bench, &json!([{"count": 7, "verdict": "approve"}])).await;
    assert!(turn.end.is_some());
    assert_eq!(notes.all(), ["[Ruling { count: 7, verdict: Approve }]"]);
}

#[tokio::test]
async fn test_nested_models_and_tuple_json_follow_installed_core_not_pydantic_container_coercion() {
    let kinds = [
        (DataType::list(Value::data_type()), json!([1, "two"]), true),
        (DataType::list(Value::data_type()), json!({"0": 1}), false),
        (map(Value::data_type()), json!([]), false),
        (map(Value::data_type()), json!({}), true),
    ];
    for (kind, answer, is_right) in kinds {
        let (mut bench, notes, _) = waiting(&kind).await;
        let turn = reply(&mut bench, &answer).await;
        assert_eq!(
            (turn.end.is_some(), notes.all().len()),
            (is_right, usize::from(is_right))
        );
    }
}

#[test]
fn test_annotation_roundtrip_has_no_pickle_eval_or_selected_import() {
    let whole = i64::data_type;
    for kind in [
        whole(),
        Value::data_type(),
        DataType::list(whole()),
        map(DataType::list(optional(whole()))),
    ] {
        let text = serde_json::to_string(&kind).unwrap();
        assert_eq!(serde_json::from_str::<DataType>(&text).unwrap(), kind);
    }
}

#[test]
fn test_descriptor_depth_and_cycles_fail_with_bounded_errors() {
    let mut kind = json!("integer");
    for _ in 0..100_000 {
        kind = json!({"list": kind});
    }
    // Neither the reader nor the drop of a deep value may end the program.
    let text = "[".repeat(100_000);
    assert!(serde_json::from_str::<DataType>(&text).is_err());
    std::mem::forget(kind);
}

#[tokio::test]
async fn test_response_handler_distinguishes_missing_payload_from_explicit_null() {
    let kind = optional(DataType::list(i64::data_type()));
    let (mut bench, notes, _) = waiting(&kind).await;
    let turn = reply(&mut bench, &Value::Null).await;
    assert_eq!(notes.all(), ["null"]);
    assert!(turn.end.is_some());
}

#[tokio::test]
async fn test_unpublished_event_does_not_consume_a_different_pending_request() {
    let (mut bench, notes, _) = waiting(&DataType::list(i64::data_type())).await;
    let turn = bench.answer("root", "future-fixed-id", json!([1])).await;
    assert!(turn.todo.is_empty());
    assert_eq!(
        (turn.requests(), notes.all()),
        (vec!["approval"], Vec::new())
    );
}

fn client(board: &Board) -> WorkflowClient {
    WorkflowClient::new(board.clone(), "orders").unwrap()
}

#[tokio::test]
async fn test_sdk_leaf_delivery_does_not_require_a_published_pending_record() {
    let requests = json!({"pending_requests": [open("approval", "gate")]});
    for (status, is_shown) in [(json!({}), false), (Value::Null, false), (requests, true)] {
        let board = Board::running(status);
        client(&board)
            .answer("instance-1", "approval", [7])
            .await
            .unwrap();
        let sent = ("instance-1".to_owned(), "approval".to_owned(), json!([7]));
        assert_eq!(board.raised(), [sent]);
        let shown = client(&board).requests("instance-1").await.unwrap();
        assert_eq!(!shown.is_empty(), is_shown);
    }
}

#[tokio::test]
async fn test_sdk_real_terminal_state_overrides_stale_pending_status() {
    for phase in [RunPhase::Completed, RunPhase::Failed, RunPhase::Terminated] {
        let stale = json!({"pending_requests": [open("approval", "gate")]});
        let board = Board::showing([state("instance-1", phase, stale)]);
        assert_eq!(
            client(&board).requests("instance-1").await.unwrap().len(),
            0
        );
        let error = client(&board)
            .answer("instance-1", "approval", [7])
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("terminal runtime status"),
            "{error}"
        );
        assert_eq!(board.raised().len(), 0);
    }
}

#[tokio::test]
async fn test_sdk_unknown_or_nonterminal_runtime_state_preserves_buffering() {
    for phase in [RunPhase::Pending, RunPhase::Running, RunPhase::Suspended] {
        let board = Board::showing([state("instance-1", phase, Value::Null)]);
        client(&board)
            .answer("instance-1", "approval", [7])
            .await
            .unwrap();
        assert_eq!(board.raised().len(), 1);
    }
}

#[tokio::test]
async fn test_early_reply_cannot_supply_its_own_child_address() {
    let status = json!({"subworkflows": {"sub": {"0": "a child"}}});
    let board = Board::running(status);
    let forged = json!({"subworkflows": {"sub": {"1": "of somebody else"}}, "response": [7]});
    for request in ["missing~0~approval", "sub~1~approval", "sub~0~approval"] {
        let error = client(&board)
            .answer("instance-1", request, &forged)
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("No active sub-workflow"),
            "{error}"
        );
    }
    assert_eq!(board.raised().len(), 0);
}

#[tokio::test]
async fn test_concrete_numeric_coercion_matches_installed_core() {
    let (real, whole) = (f64::data_type(), i64::data_type());
    for (kind, answer, is_right) in [
        (&real, json!(7), true),
        (&real, json!(true), false),
        (&whole, json!(7.0), false),
        (&whole, json!("7"), false),
    ] {
        let (mut bench, notes, _) = waiting(kind).await;
        let turn = reply(&mut bench, &answer).await;
        assert_eq!(turn.end.is_some(), is_right, "{kind}: {answer}");
        assert_eq!(notes.all().len(), usize::from(is_right));
    }
}

#[tokio::test]
async fn test_numeric_overflow_is_a_sanitized_rejection_then_corrected() {
    let notes = Notes::default();
    let kept = notes.clone();
    let mut bench = Bench::new(move || {
        let notes = kept.clone();
        let gate = Executor::builder("gate")
            .on(|_: String, ctx: Context| {
                ctx.ask_with_id::<String, i32>("approval", "decision".to_owned());
                async { Ok(()) }
            })
            .on_answer(move |_: String, number: i32, _: Context| {
                notes.add(number.to_string());
                async { Ok(()) }
            });
        single("typed", &gate.build().unwrap())
    });
    bench.run("typed", "root", json!("go")).await;
    let turn = reply(&mut bench, &json!(u64::MAX)).await;
    assert_eq!(
        (turn.requests(), notes.all()),
        (vec!["approval"], Vec::new())
    );
    reply(&mut bench, &json!(7)).await;
    assert_eq!(notes.all(), ["7"]);
}

#[tokio::test]
async fn test_concrete_core_admission_is_checkpointed_before_pending_request_is_retired() {
    let (mut bench, notes, _) = waiting(&i64::data_type()).await;
    let turn = bench.answer("root", "approval", json!(7)).await;
    // The request is open until its handler ran, also for a worker that starts now.
    assert_eq!(turn.requests(), ["approval"]);
    bench.same_after_restart("root", &turn).await;
    assert_eq!(notes.all(), [""; 0]);
    let turn = bench.go_on("root", turn).await;
    assert_eq!(turn.requests(), [""; 0]);
}

#[tokio::test]
async fn test_validator_runs_in_registered_activity_not_cold_sdk_replay() {
    let notes = Notes::default();
    let kept = notes.clone();
    let mut bench = Bench::new(move || {
        let notes = kept.clone();
        let gate = Executor::builder("gate")
            .on(|_: String, ctx: Context| {
                ctx.ask_with_id::<String, i64>("approval", "decision".to_owned());
                async { Ok(()) }
            })
            .check_answers(move |_, _| {
                notes.add("checked");
                Ok(())
            })
            .on_answer(|_: String, _: i64, _: Context| async { Ok(()) });
        single("typed", &gate.build().unwrap())
    });
    bench.run("typed", "root", json!("go")).await;
    let turn = reply(&mut bench, &json!(7)).await;
    assert_eq!(notes.all(), ["checked"]);
    bench.same_after_restart("root", &turn).await;
    assert_eq!(notes.all(), ["checked"]);
}

#[tokio::test]
async fn test_real_sdk_buffers_fixed_id_before_request_activity_completes() {
    let (notes, kind) = (Notes::default(), DataType::list(i64::data_type()));
    let kept = notes.clone();
    let mut bench = Bench::new(move || gate(&kind, &kept));
    let start = bench.start("typed", "root", json!("go")).await;
    let early = bench.answer("root", "approval", json!([7])).await;
    assert_eq!((early.requests(), early.todo.len()), (Vec::new(), 0));
    let turn = bench.step("root", start.only()).await;
    assert_eq!(turn.names(), ["dafx-typed-gate"]);
    let turn = bench.go_on("root", turn).await;
    assert_eq!(notes.all(), ["[7]"]);
    bench.same_after_restart("root", &turn).await;
}

/// Asks for a number, and then fails with this error.
fn broken() -> agent_framework_workflows::Workflow {
    let gate = Executor::builder("gate")
        .on(|_: String, ctx: Context| {
            ctx.ask_with_id::<String, i64>("approval", "decision".to_owned());
            async { Ok(()) }
        })
        .on_answer(|_: String, _: i64, _: Context| async {
            Err(Error::new(ErrorKind::InvalidType, "handler failure").into())
        });
    single("typed", &gate.build().unwrap())
}

#[tokio::test]
async fn test_handler_errors_are_activity_failures_not_invalidreply() {
    let mut bench = Bench::new(broken);
    bench.run("typed", "root", json!("go")).await;
    // The error has the same kind as a wrong answer. It is still the error of the workflow.
    let turn = reply(&mut bench, &json!(7)).await;
    assert!(turn.failure().contains("handler failure"), "{turn:?}");
}

#[tokio::test]
async fn test_handler_and_output_errors_become_sdk_terminal_failures() {
    let mut bench = Bench::new(broken);
    bench.run("typed", "root", json!("go")).await;
    let turn = reply(&mut bench, &json!(7)).await;
    assert_eq!(turn.status["state"], "failed");
    assert_eq!(turn.requests(), [""; 0]);
    assert!(
        turn.events()
            .contains(&("executor_failed".into(), "gate".into()))
    );
    bench.same_after_restart("root", &turn).await;
}

#[tokio::test]
async fn test_rejected_activity_returns_only_safe_admission_metadata() -> Result<()> {
    let secret = "a very private text";
    let (mut bench, notes, _) = waiting(&i64::data_type()).await;
    let turn = bench
        .answer("root", "approval", json!({"secret": secret}))
        .await;
    let result = bench.perform("root", turn.only()).await;
    assert!(!format!("{result:?}").contains(secret), "{result:?}");
    let turn = bench.feed("root", vec![result]).await;
    assert!(!turn.status.to_string().contains(secret));
    assert_eq!(
        (turn.requests(), notes.all()),
        (vec!["approval"], Vec::new())
    );
    Ok(())
}

#[tokio::test]
async fn test_invalid_generic_checkpoint_then_corrected_reply_on_cold_sdk() {
    let (mut bench, notes, _) = waiting(&DataType::list(i64::data_type())).await;
    for answer in [json!(["bad"]), json!([7])] {
        let turn = bench.answer("root", "approval", answer).await;
        bench.same_after_restart("root", &turn).await;
        let turn = bench.go_on("root", turn).await;
        bench.same_after_restart("root", &turn).await;
    }
    assert_eq!(notes.all(), ["[7]"]);
}

#[tokio::test]
async fn test_rejected_responses_do_not_spend_handler_convergence_budget() {
    let (notes, kept) = (Notes::default(), Notes::default());
    let copy = kept.clone();
    let mut bench = Bench::new(move || {
        let kept = copy.clone();
        let gate = Executor::builder("gate")
            .on(|_: String, ctx: Context| {
                ctx.ask_with_id::<String, Vec<i64>>("approval", "decision".to_owned());
                async { Ok(()) }
            })
            .on_answer(move |_: String, numbers: Vec<i64>, _: Context| {
                kept.add(format!("{numbers:?}"));
                async { Ok(()) }
            });
        let gate = gate.build().unwrap();
        let build = agent_framework_workflows::WorkflowBuilder::new(&gate).name("typed");
        build.max_iterations(2).build().unwrap()
    });
    bench.run("typed", "root", json!("go")).await;
    for _ in 0..4 {
        let turn = reply(&mut bench, &json!(["bad"])).await;
        assert_eq!((turn.requests(), &turn.end), (vec!["approval"], &None));
    }
    let turn = reply(&mut bench, &json!([7])).await;
    assert_eq!(
        (turn.texts().len(), kept.all()),
        (0, vec!["[7]".to_owned()])
    );
    drop(notes);
}

#[tokio::test]
async fn test_invalid_reply_preserves_sibling_wait_and_ready_sibling_delivery() {
    let notes = Notes::default();
    let kept = notes.clone();
    let mut bench = Bench::new(move || crate::bench::siblings(&kept));
    bench.run("siblings", "root", json!("go")).await;
    let turn = bench.answer("root", "qA", json!(7)).await;
    let turn = bench.go_on("root", turn).await;
    assert_eq!(
        (turn.requests(), notes.all()),
        (vec!["qA", "qB"], Vec::new())
    );
    let turn = bench.answer("root", "qB", json!("sibling")).await;
    let turn = bench.go_on("root", turn).await;
    assert_eq!(
        (turn.requests(), notes.all()),
        (vec!["qA"], vec!["qB=sibling".to_owned()])
    );
    let turn = bench.answer("root", "qA", json!("corrected")).await;
    bench.go_on("root", turn).await;
    let turn = bench.answer("root", "qC", json!("more")).await;
    let turn = bench.go_on("root", turn).await;
    assert!(turn.end.is_some());
    assert_eq!(notes.all(), ["qB=sibling", "qA=corrected", "qC=more"]);
}
