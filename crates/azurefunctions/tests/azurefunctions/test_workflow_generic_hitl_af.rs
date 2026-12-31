//! The type of an answer from outside, over the routes and in the steps of the app.

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_durable::backend::RunPhase;
use agent_framework_workflows::{Context, DataType, Executor, Workflow, WorkflowData};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::host::functions;
use crate::stage::{
    Notes, Stage, app_of, asking, child, inside_of, json_of, open, respond, single, stage, start,
    state, status,
};

const NAME: &str = "generic-hitl";
const RUN: &str = "dafx-generic-hitl";
const STEP: &str = "dafx-generic-hitl-gate";

fn whole() -> DataType {
    i64::data_type()
}

fn numbers() -> DataType {
    DataType::list(whole())
}

fn optional(kind: DataType) -> DataType {
    DataType::OneOf(vec![kind, DataType::named("null")])
}

fn map(kind: DataType) -> DataType {
    DataType::Map(Box::new(kind))
}

fn host_for(kind: &DataType) -> (Stage, Notes) {
    let (notes, kind) = (Notes::default(), kind.clone());
    let kept = notes.clone();
    (stage(move || asking(NAME, &kind, &kept)), notes)
}

/// A run that waits for an answer of this type.
async fn waiting(kind: &DataType) -> (Stage, Notes) {
    let (host, notes) = host_for(kind);
    host.run_root(NAME, &json!("decision")).await;
    assert_eq!(host.questions(NAME).await, ["approval"]);
    (host, notes)
}

async fn send(host: &Stage, answer: &Value) {
    let code = host.reply(NAME, "approval", answer).await;
    assert_eq!(code, 200, "{answer}");
}

fn phase(host: &Stage) -> RunPhase {
    host.state_of("root").unwrap().phase
}

#[tokio::test]
async fn test_http_generic_response_keeps_pending_after_invalid_then_accepts_correction() {
    let either = DataType::OneOf(vec![numbers(), String::data_type()]);
    let typed = json!({"response_type": "builtins:object", "response": ["bad"]});
    let cases = [
        (numbers(), json!(["bad"]), json!([1])),
        (DataType::list(bool::data_type()), json!([1]), json!([true])),
        (map(numbers()), json!({"x": ["1"]}), json!({"x": [1]})),
        (optional(numbers()), json!([null]), Value::Null),
        (either, json!(["bad"]), json!("yes")),
        (numbers(), typed, json!([1])),
    ];
    for (kind, wrong, right) in cases {
        let (host, notes) = waiting(&kind).await;
        let first = host.root(NAME).await;
        let question = &first["pendingHumanInputRequests"][0];
        assert_eq!(question["responseType"], kind.to_string());
        assert_eq!(question["requestData"], "decision");
        assert_eq!(question["sourceExecutor"], "gate");

        // A body without a word is no `null`.
        let empty = respond(NAME, "root", "approval", "");
        assert_eq!(host.respond(NAME, &empty).await.status, 400);
        assert_eq!(host.log().raised, []);

        for _ in 0..2 {
            // The scheduler has the answer. The run did not take it.
            send(&host, &wrong).await;
            assert_eq!(host.log().raised.last().unwrap().2, wrong);
            assert_eq!(host.root(NAME).await, first, "{kind}: {wrong}");
            assert_eq!(notes.all(), [Value::Null; 0]);
        }
        send(&host, &right).await;
        assert_eq!(notes.all(), std::slice::from_ref(&right));
        assert_eq!(host.outputs("root"), std::slice::from_ref(&right));
        assert_eq!(host.log().steps.len(), 4);

        // Nobody can answer a run that ended.
        let sent = host.log().raised.len();
        let code = host.reply(NAME, "approval", &right).await;
        assert_eq!((code, host.log().raised.len()), (409, sent));
    }
}

#[tokio::test]
async fn test_http_leaf_delivery_does_not_require_a_published_pending_record() {
    let shown = |record: Value| json!({"pending_requests": record});
    let cases = [
        (Value::Null, "approval"),
        (json!([]), "approval"),
        (json!({"state": "running"}), "approval"),
        (shown(json!({})), "approval"),
        (shown(json!([null])), "approval"),
        (shown(json!([open("other", "gate")])), "approval"),
        (shown(json!([open("approval", "gate")])), "approval"),
        (shown(json!([open("auto::0", "gate")])), "auto::0"),
    ];
    for (shown, question) in cases {
        for is_nested in [false, true] {
            let (host, notes) = host_for(&numbers());
            let below = child("root", "sub", 0);
            let mut root = state("root", RUN, RunPhase::Running);
            root.status = Some(shown.clone());
            if is_nested {
                root.status = Some(inside_of("sub", &[&below]));
                let mut inner = state(&below, RUN, RunPhase::Running);
                inner.parent = Some("root".to_owned());
                inner.status = Some(shown.clone());
                host.show([inner]);
            }
            host.show([root]);
            let (id, target) = if is_nested {
                (format!("sub~0~{question}"), below)
            } else {
                (question.to_owned(), "root".to_owned())
            };
            // The body is only the answer. It cannot name a type or another question.
            let body = json!({"response_type": "a:b", "request_id": "other", "response": null});

            let code = host.reply(NAME, &id, &body).await;

            assert_eq!(code, 200, "{shown}");
            let raised = (target, question.to_owned(), body);
            assert_eq!(host.log().raised, [raised]);
            assert_eq!(notes.all(), [Value::Null; 0]);
        }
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

/// Asks for an answer of this Rust type, with a rule of its own that notes each look.
fn typed<A>(notes: &Notes) -> Workflow
where
    A: WorkflowData + Serialize,
{
    let (looks, notes) = (notes.clone(), notes.clone());
    let gate = Executor::builder("gate")
        .on(|question: Value, ctx: Context<(), Value>| {
            ctx.ask_with_id::<Value, A>("approval", question);
            async { Ok(()) }
        })
        .check_answers(move |_, _| {
            looks.add("checked");
            Ok(())
        })
        .on_answer(move |_: Value, answer: A, ctx: Context<(), Value>| {
            let answer = serde_json::to_value(answer).unwrap();
            notes.add(answer.clone());
            ctx.output(answer);
            async { Ok(()) }
        });
    single(NAME, &gate.build().unwrap())
}

async fn waiting_for<A: WorkflowData + Serialize>() -> (Stage, Notes) {
    let notes = Notes::default();
    let kept = notes.clone();
    let host = stage(move || typed::<A>(&kept));
    host.run_root(NAME, &json!("decision")).await;
    (host, notes)
}

#[tokio::test]
async fn test_http_nested_custom_model_uses_installed_core_admission_rules() {
    use std::collections::BTreeMap;

    let (host, notes) = waiting_for::<BTreeMap<String, Vec<Ruling>>>().await;
    for wrong in [
        json!({"x": [{"count": "7", "verdict": "approve"}]}),
        json!({"x": [{"count": 7, "verdict": "other"}]}),
        json!([{"count": 7, "verdict": "approve"}]),
    ] {
        send(&host, &wrong).await;
        assert_eq!(host.questions(NAME).await, ["approval"], "{wrong}");
        assert_eq!(notes.all(), [Value::Null; 0]);
    }
    let right = json!({"x": [{"count": 7, "verdict": "approve"}]});
    send(&host, &right).await;
    assert_eq!(notes.all(), [json!("checked"), right.clone()]);
    assert_eq!(host.outputs("root"), [right]);
}

#[tokio::test]
async fn test_http_unpublished_event_does_not_consume_a_different_pending_request() {
    let (host, notes) = waiting(&numbers()).await;
    let code = host.reply(NAME, "arbitrary-request-id", &json!([1])).await;
    assert_eq!(code, 200);
    let raised = (
        "root".to_owned(),
        "arbitrary-request-id".to_owned(),
        json!([1]),
    );
    assert_eq!(host.log().raised, [raised]);
    assert_eq!(host.questions(NAME).await, ["approval"]);
    assert_eq!(notes.all(), [Value::Null; 0]);
    assert_eq!(host.log().steps.len(), 1);
}

#[tokio::test]
async fn test_functions_registered_validation_and_cold_replay_do_not_repeat_user_validators() {
    let (host, notes) = waiting_for::<Ruling>().await;
    let answer = json!({"count": 7, "verdict": "approve"});
    send(&host, &answer).await;
    let expected = [json!("checked"), answer];
    assert_eq!(notes.all(), expected);
    for _ in 0..2 {
        host.cold("root").await;
    }
    assert_eq!(notes.all(), expected);
}

#[tokio::test]
async fn test_functions_invalid_generic_checkpoint_and_corrected_reply_survive_cold_replay() {
    let (host, notes) = waiting(&numbers()).await;
    for answer in [json!(["bad"]), json!([7])] {
        send(&host, &answer).await;
        let shown = host.state_of("root").unwrap().status;
        let (_, again) = host.cold("root").await;
        assert_eq!(again, shown);
    }
    assert_eq!(notes.all(), [json!([7])]);
    assert_eq!(host.outputs("root"), [json!([7])]);
}

#[tokio::test]
async fn test_functions_concrete_core_admission_preserves_pending_until_activity_checkpoint() {
    let (real, text) = (f64::data_type(), String::data_type());
    for (kind, answer, right, is_right) in [
        (whole(), json!(123), json!(456), true),
        (whole(), json!(true), json!(456), false),
        (whole(), json!("123"), json!(456), false),
        (whole(), json!("not-an-int"), json!(456), false),
        (whole(), json!(1.0), json!(456), false),
        (whole(), Value::Null, json!(456), false),
        (text.clone(), json!("123"), json!("corrected"), true),
        (text.clone(), json!(123), json!("corrected"), false),
        (text, Value::Null, json!("corrected"), false),
        (real.clone(), json!(7), json!(8.0), true),
        (real, json!(true), json!(8.0), false),
    ] {
        let (host, notes) = waiting(&kind).await;
        let request = respond(NAME, "root", "approval", answer.to_string());
        assert_eq!(host.respond(NAME, &request).await.status, 200);
        // The question is open until the step ended, also for a program that starts now.
        assert_eq!(host.questions(NAME).await, ["approval"]);
        assert_eq!(host.waiting().len(), 1);
        assert_eq!(notes.all(), [Value::Null; 0]);

        host.work().await;
        if !is_right {
            assert_eq!(host.questions(NAME).await, ["approval"], "{kind}: {answer}");
            assert_eq!(notes.all(), [Value::Null; 0]);
            send(&host, &right).await;
        }
        let expected = if is_right { answer } else { right };
        assert_eq!(notes.all(), std::slice::from_ref(&expected));
        assert_eq!(host.outputs("root"), [expected]);
    }
}

#[tokio::test]
async fn test_http_real_terminal_state_never_advertises_or_accepts_stale_requests() {
    for phase in [RunPhase::Completed, RunPhase::Failed, RunPhase::Terminated] {
        for is_nested in [false, true] {
            let (host, _) = host_for(&numbers());
            let below = child("root", "sub", 0);
            let stale = Some(crate::stage::waiting("approval", "gate"));
            let mut root = state("root", RUN, phase);
            root.status.clone_from(&stale);
            if is_nested {
                root = state("root", RUN, RunPhase::Running);
                root.status = Some(inside_of("sub", &[&below]));
                let mut inner = state(&below, RUN, phase);
                inner.parent = Some("root".to_owned());
                inner.status = stale;
                host.show([inner]);
            }
            host.show([root]);

            let body = host.root(NAME).await;
            assert_eq!(body.get("pendingHumanInputRequests"), None);
            let (question, expected) = if is_nested {
                ("sub~0~approval", 404)
            } else {
                ("approval", 409)
            };
            assert_eq!(host.reply(NAME, question, &json!([7])).await, expected);
            assert_eq!(host.log().raised, []);
        }
    }
}

#[tokio::test]
async fn test_http_absent_or_nonterminal_runtime_status_preserves_early_delivery() {
    for phase in [RunPhase::Running, RunPhase::Pending, RunPhase::Suspended] {
        let (host, _) = host_for(&numbers());
        host.show([state("root", RUN, phase)]);
        assert_eq!(host.reply(NAME, "approval", &json!([7])).await, 200);
        let raised = ("root".to_owned(), "approval".to_owned(), json!([7]));
        assert_eq!(host.log().raised, [raised]);
    }
}

#[tokio::test]
async fn test_http_early_fixed_id_is_buffered_by_real_sdk_then_validated_by_registered_activity() {
    let (host, notes) = host_for(&numbers());
    let request = start(NAME, "\"decision\"").with_query("runId", "root");
    assert_eq!(host.start(NAME, &request).await.status, 202);
    // The step that asks did not run yet.
    let request = respond(NAME, "root", "approval", "[7]");
    assert_eq!(host.respond(NAME, &request).await.status, 200);
    assert_eq!(host.questions(NAME).await, [""; 0]);
    assert_eq!(notes.all(), [Value::Null; 0]);

    host.work().await;

    assert_eq!(notes.all(), [json!([7])]);
    assert_eq!(host.outputs("root"), [json!([7])]);
    assert_eq!(host.log().steps.len(), 2);
    host.cold("root").await;
    assert_eq!(notes.all().len(), 1);
}

/// Asks for a number, and then fails: with an error, or with an output that has no JSON form.
fn broken(has_wrong_output: bool, notes: &Notes) -> Workflow {
    #[derive(Debug, Clone, Deserialize)]
    struct Secret;

    impl Serialize for Secret {
        fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("no form"))
        }
    }

    impl WorkflowData for Secret {
        fn data_type() -> DataType {
            DataType::named("secret")
        }
    }

    let notes = notes.clone();
    let gate = Executor::builder("gate")
        .on(|question: Value, ctx: Context<(), Secret>| {
            ctx.ask_with_id::<Value, i64>("approval", question);
            async { Ok(()) }
        })
        .on_answer(move |_: Value, answer: i64, ctx: Context<(), Secret>| {
            notes.add(answer);
            let result = if has_wrong_output {
                ctx.output(Secret);
                Ok(())
            } else {
                // The kind of a wrong answer. It is still the error of the workflow.
                Err(Error::new(ErrorKind::InvalidType, "Application handler failed").into())
            };
            async { result }
        });
    single(NAME, &gate.build().unwrap())
}

#[tokio::test]
async fn test_functions_handler_and_output_errors_remain_terminal_failures() {
    for has_wrong_output in [false, true] {
        let notes = Notes::default();
        let kept = notes.clone();
        let host = stage(move || broken(has_wrong_output, &kept));
        host.run_root(NAME, &json!("decision")).await;
        send(&host, &json!(7)).await;
        assert_eq!(phase(&host), RunPhase::Failed);
        assert_eq!(notes.all(), [json!(7)]);
        let body = host.root(NAME).await;
        assert_eq!(body["runtimeStatus"], "Failed");
        assert_eq!(body.get("pendingHumanInputRequests"), None);
        assert_ne!(body["error"], Value::Null);
    }
}

#[tokio::test]
async fn test_functions_numeric_overflow_keeps_request_pending_for_correction() {
    let (host, notes) = waiting_for::<i32>().await;
    send(&host, &json!(u64::MAX)).await;
    assert_eq!(host.questions(NAME).await, ["approval"]);
    assert_eq!(notes.all(), [Value::Null; 0]);
    send(&host, &json!(7)).await;
    assert_eq!(notes.all(), [json!("checked"), json!(7)]);
    assert_eq!(host.outputs("root"), [json!(7)]);
}

#[tokio::test]
async fn test_af_worker_harness_uses_the_apps_registered_functions() {
    let app = app_of(|| asking(NAME, &numbers(), &Notes::default()));
    assert_eq!(functions(&app, "orchestrationTrigger"), [RUN]);
    assert_eq!(functions(&app, "activityTrigger"), [STEP]);
    let host = Stage::new(app);
    host.run_root(NAME, &json!("decision")).await;
    assert_eq!(host.log().steps[0].0, STEP);
    let reply = host.status(NAME, &status(NAME, "root")).await;
    assert_eq!(json_of(&reply).0, 200);
}
