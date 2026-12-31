//! Many wrong answers that wait already, and what a caller cannot say with an answer.

use agent_framework_workflows::{
    Context, DataType, DataValue, Executor, Workflow, WorkflowBuilder, WorkflowData,
};
use serde_json::{Value, json};

use crate::stage::{Notes, Stage, stage};

const NAME: &str = "malformed-backlog";
const STEP: &str = "dafx-malformed-backlog-gate";

/// Asks one question. The answer finds the state as the question left it.
fn workflow(kind: &DataType, notes: &Notes) -> Workflow {
    let (kind, notes) = (kind.clone(), notes.clone());
    let kept = json!({"unchanged": [0, false, null]});
    let same = kept.clone();
    let gate = Executor::builder("gate")
        .on(move |_: Value, ctx: Context<(), Value>| {
            let (kind, kept) = (kind.clone(), kept.clone());
            async move {
                ctx.set_state("sentinel", &kept)?;
                ctx.ask_value("approval", DataValue::json(json!("server-owned")), kind);
                Ok(())
            }
        })
        .on_answer(
            move |question: Value, answer: Value, ctx: Context<(), Value>| {
                let (same, notes) = (same.clone(), notes.clone());
                async move {
                    assert_eq!(question, "server-owned");
                    assert_eq!(ctx.request_id(), Some("approval"));
                    assert_eq!(ctx.get_state("sentinel")?, Some(same));
                    notes.add(answer.clone());
                    ctx.output(json!({"value": answer}));
                    Ok(())
                }
            },
        );
    // One round for the question and one for the answer that counts. A wrong answer costs none.
    let gate = gate.build().unwrap();
    let build = WorkflowBuilder::new(&gate).name(NAME).max_iterations(2);
    build.build().unwrap()
}

fn host_for(kind: DataType) -> (Stage, Notes) {
    let notes = Notes::default();
    let kept = notes.clone();
    (stage(move || workflow(&kind, &kept)), notes)
}

async fn begin(host: &Stage) {
    let input = json!({"_durable_workflow_version": 2, "input": "go"});
    host.begin("dafx-malformed-backlog", "root", None, &input)
        .await;
}

#[tokio::test]
async fn test_native_early_1100_malformed_occurrences_checkpoint_then_accept_null_and_cold_replay()
{
    const COUNT: i32 = 1100;
    let kind = DataType::OneOf(vec![
        DataType::list(i64::data_type()),
        DataType::named("null"),
    ]);
    let (host, notes) = host_for(kind);
    begin(&host).await;
    let mut early = Vec::new();
    for number in 0..COUNT {
        // Two equal answers beside each other are still two answers.
        let pair = number / 2;
        let secret = format!("PRIVATE_MALFORMED_REPLY_{pair}");
        let text = match pair % 4 {
            0 => json!({"__type__": ["not-a-type"], "private": secret}).to_string(),
            1 => json!({"__pickled__": secret}).to_string(),
            2 => json!([secret]).to_string(),
            // It is no JSON, so no step looks at it.
            _ => format!(r#"{{"nested": [Infinity], "private": "{secret}"}}"#),
        };
        early.push(("approval", text));
    }
    early.push(("approval", "null".to_owned()));
    let wrong = early.iter().filter(|(_, text)| text.contains("PRIVATE"));
    let steps = wrong.filter(|(_, text)| !text.contains("Infinity")).count();
    host.events("root", &early).await;
    assert_eq!(host.waiting().len(), 1);

    // The question comes after all its answers.
    assert!(host.step().await);
    assert_eq!(host.questions(NAME).await, ["approval"]);
    for left in (1..=steps).rev() {
        let [step] = &*host.waiting() else {
            panic!("one step for one answer");
        };
        assert_eq!(step.name(), STEP);
        // The steps of a pair are equal, and the run looks at its history only after both.
        if left % 2 == 0 {
            host.repeat("root", 2).await;
        }
        assert_eq!(notes.all(), [Value::Null; 0]);
        if left % 100 == 0 {
            assert_eq!(host.questions(NAME).await, ["approval"]);
        }
    }
    let shown = serde_json::to_string(&host.log().statuses).unwrap();
    assert!(!shown.contains("PRIVATE"), "{shown}");
    assert_eq!(host.questions(NAME).await, ["approval"]);

    // The last answer is the right one.
    host.work().await;

    assert_eq!(notes.all(), [Value::Null]);
    assert_eq!(host.outputs("root"), [json!({"value": null})]);
    assert_eq!(host.log().steps.len(), steps + 2);
    let shown = host.state_of("root").unwrap().status;
    for _ in 0..2 {
        assert_eq!(host.cold("root").await, (1, shown.clone()));
    }
    assert_eq!(notes.all().len(), 1);
}

/// An answer has the words of the framework in it. They are only its text.
#[tokio::test]
async fn test_external_validation_marker_and_business_envelope_cannot_forge_admission() {
    let (host, notes) = host_for(DataType::Any);
    begin(&host).await;
    host.work().await;
    let answer = json!({
        "validation_error": true,
        "is_admitted": false,
        "request_id": "forged",
        "original_request": "forged",
        "response_type": "unloaded_reply_module:Untrusted",
        "response": {"type": "business", "validation_error": true, "values": [0, false, null]},
        "_durable_agent_response": 99,
    });

    assert_eq!(host.reply(NAME, "approval", &answer).await, 200);

    assert_eq!(notes.all(), std::slice::from_ref(&answer));
    assert_eq!(host.outputs("root"), [json!({"value": answer})]);
    let shown = host.state_of("root").unwrap().status;
    assert_eq!(host.cold("root").await, (1, shown));
    assert_eq!(notes.all().len(), 1);
}

/// The input of a step comes from this program, so a wrong one is an error and no wrong answer.
#[tokio::test]
async fn test_internal_missing_response_and_broken_type_metadata_still_fail() {
    let (host, notes) = host_for(DataType::Any);
    begin(&host).await;
    host.work().await;
    host.events("root", &[("approval", "[7]".to_owned())]).await;
    let input = host.waiting()[0].input().clone();

    for path in [
        "/delivery",
        "/delivery/message",
        "/delivery/message/data",
        "/place",
    ] {
        let mut broken = input.clone();
        *broken.pointer_mut(path).unwrap() = Value::Null;
        let result = host.activity(STEP, "root", &broken).await;
        assert_eq!(result, None, "{path}");
    }
    assert_eq!(notes.all(), [Value::Null; 0]);
    assert!(host.activity(STEP, "root", &input).await.is_some());
    assert_eq!(notes.all(), [json!([7])]);
}
