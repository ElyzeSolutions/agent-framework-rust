//! The answers of a caller to the questions of a workflow.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_foundry_hosting::{UriPolicy, WorkflowTurn};
use agent_framework_testkit::ActingAgent;
use agent_framework_workflows::{
    AgentExecutor, Context, DataType, DataValue, Executor, Workflow, WorkflowBuilder, WorkflowData,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::support::flows::{Flows, Notes, calls_of, flow, is_answer, result, review, texts};
use crate::support::{Reply, contents_of, input_of, says};

const FILE: &str = "gs://bucket/file.pdf";

#[tokio::test]
async fn test_generic_pending_replies_are_complete_and_consumed_once() {
    for stream in [false, true] {
        let decisions = Notes::default();
        let seen = decisions.clone();
        let caller = Flows::new(move || flow(&review(&seen))).caller();
        let first = caller.say("review").await;
        let ids = calls_of(&first);
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
        let full = vec![result(&ids[0], "true"), result(&ids[1], "false")];
        let twice = vec![full[0].clone(), full[0].clone(), full[1].clone()];
        let wrong = [
            (
                vec![full[0].clone()],
                "complete pending workflow request batch",
            ),
            (twice, "Duplicate workflow replies"),
        ];
        for (replies, text) in wrong {
            let refused = caller.follow(replies, &first).await;
            refused.assert_wrong(text);
            assert_eq!(refused.answer()["output"], json!([]));
        }
        let completed = caller.follow(full.clone(), &first).await;
        assert_eq!(
            texts(&completed.complete()),
            ["review:true", "review:false"]
        );
        let replay = caller.follow_as(full, &first, stream).await;
        replay.assert_wrong("stale or forked");
        assert_eq!(replay.answer()["output"], json!([]));
        assert_eq!(decisions.all(), ["true", "false"]);
        assert_eq!(caller.stored(&completed.id()).await, completed.answer());
    }
}

/// Asks two questions, and gives both answers to a model.
fn review_before_model(model: &ActingAgent) -> Workflow {
    let ask = |message: String, ctx: Context| async move {
        ctx.ask_with_id::<_, String>("first", message.clone());
        ctx.ask_with_id::<_, String>("second", message);
        Ok(())
    };
    let decide = |_: String, reply: String, ctx: Context<String>| async move {
        let mut replies: Vec<String> = ctx.get_state("replies")?.unwrap_or_default();
        replies.push(reply);
        ctx.set_state("replies", &replies)?;
        if replies.len() == 2 {
            ctx.send(replies.join(" "));
        }
        Ok(())
    };
    let build = Executor::builder("review").on(ask).on_answer(decide);
    let review = build.build().unwrap();
    let model = AgentExecutor::new(Arc::new(model.clone())).id("model");
    let build = WorkflowBuilder::new(&review).name("foreground-hitl");
    build.edge(&review, model.build().unwrap()).build().unwrap()
}

#[tokio::test]
async fn test_hitl_foreground_provider_progress_completes_and_persists() {
    for (stream, restart) in [(false, false), (false, true), (true, false), (true, true)] {
        let model = says("APPROVED");
        let of_flow = model.clone();
        let flows = Flows::new(move || review_before_model(&of_flow));
        let mut caller = flows.caller();
        let first = caller.say("review").await;
        let ids = calls_of(&first);
        assert_eq!(model.requests().len(), 0);
        if restart {
            caller = flows.caller();
        }
        let replies = vec![result(&ids[0], "approved"), result(&ids[1], "confirmed")];
        let done = caller.follow_as(replies.clone(), &first, stream).await;
        assert_eq!(texts(&done.complete()), ["APPROVED"]);
        assert_eq!(
            contents_of(&input_of(&model, 0), "text")[0]["text"],
            "approved confirmed"
        );
        let stored = caller.stored(&done.id()).await;
        assert_eq!(
            (&stored["status"], texts(&stored)),
            (&json!("completed"), vec!["APPROVED".to_owned()])
        );
        caller
            .follow(replies, &first)
            .await
            .assert_wrong("stale or forked");
        assert_eq!(model.requests().len(), 1);
    }
}

/// The answers that an executor got.
pub(super) type Seen = Arc<Mutex<Vec<DataValue>>>;

/// Asks for a value of this type.
fn asking<T: WorkflowData>(seen: &Seen) -> Workflow {
    let ask = |message: String, ctx: Context| async move {
        ctx.ask_with_id::<String, T>("attachment", message);
        Ok(())
    };
    let seen = Arc::clone(seen);
    let take = move |_: String, reply: T, ctx: Context<(), String>| {
        seen.lock().unwrap().push(reply.into_value());
        async move {
            ctx.output("received".to_owned());
            Ok(())
        }
    };
    let build = Executor::builder("uri_policy_reply")
        .on(ask)
        .on_answer(take);
    flow(&build.build().unwrap())
}

#[tokio::test]
async fn test_validate_reply_part_rejects_malformed_fields() {
    let parts = [
        json!({"type": "input_text", "text": 123}),
        json!({"type": "output_text"}),
        json!({"type": "refusal", "refusal": null}),
        json!({"type": "reasoning_text", "text": ["x"]}),
        json!({"type": "input_image", "image_url": 42}),
        json!({"type": "input_image", "file_id": "file-image", "detail": 1}),
        json!({"type": "input_file", "file_id": ["file-pdf"]}),
        json!({"type": "input_file", "file_url": "https://example.com/guide.pdf", "filename": 7}),
        json!({"type": "input_file", "file_id": ""}),
        json!({"type": "computer_screenshot", "image_url": 5}),
        json!({"type": "audio"}),
        json!({"text": "missing type"}),
        json!("not a part"),
    ];
    let seen = Seen::default();
    let of_flow = Arc::clone(&seen);
    let caller = Flows::new(move || asking::<Content>(&of_flow)).caller();
    let first = caller.say("attach").await;
    for part in parts {
        let reply = result(&calls_of(&first)[0], vec![part]);
        let refused = caller.follow(vec![reply], &first).await;
        refused.assert_wrong("must contain supported Responses content parts");
    }
    assert!(seen.lock().unwrap().is_empty());
}

/// A type of the program with an attachment.
#[derive(Clone, Serialize, Deserialize)]
struct Attached {
    attachment: Content,
}

impl WorkflowData for Attached {
    fn data_type() -> DataType {
        DataType::named("attached")
    }
}

/// An answer with a forbidden address changes nothing. The same question then takes an allowed one.
async fn assert_checks_addresses<T: WorkflowData>(outputs: &[Value]) {
    for stream in [false, true] {
        let seen = Seen::default();
        let of_flow = Arc::clone(&seen);
        let flows = Flows::new(move || asking::<T>(&of_flow));
        let caller = flows.caller();
        let first = caller.say("attach").await;
        let id = &calls_of(&first)[0];
        let before = flows.states.find("").await;
        for output in outputs {
            let reply = vec![result(id, output.clone())];
            let refused = caller.follow_as(reply, &first, stream).await;
            refused.assert_wrong("attachment URI");
        }
        assert!(seen.lock().unwrap().is_empty());
        assert_eq!(flows.states.find("").await, before);
        let safe = outputs[0]
            .to_string()
            .replace("gs://bucket", "https://example.com");
        let safe: Value = serde_json::from_str(&safe).unwrap();
        caller
            .follow(vec![result(id, safe)], &first)
            .await
            .complete();
        assert_eq!(seen.lock().unwrap().len(), 1);
    }
}

/// The value itself, and its text.
fn both(value: Value) -> [Value; 2] {
    let text = value.to_string();
    [value, Value::from(text)]
}

#[tokio::test]
async fn test_workflow_reply_uri_policy_rejects_coerced_attachments_before_claim() {
    let file = json!({"type": "uri", "uri": FILE});
    let nested = json!({"type": "function_result", "call_id": "nested", "items": [file]});
    let screen = json!({"type": "computer_tool_result", "call_id": "screen", "screenshot": file});
    assert_checks_addresses::<Content>(&[file.clone(), nested.clone(), screen]).await;
    assert_checks_addresses::<Vec<Content>>(&[json!(json!([file]).to_string())]).await;
    let message = |content: &Value| json!({"role": "user", "contents": [content]}).to_string();
    assert_checks_addresses::<Message>(&[json!(message(&file)), json!(message(&nested))]).await;
    let map = both(json!({"attachment": file}));
    assert_checks_addresses::<std::collections::BTreeMap<String, Content>>(&map).await;
    assert_checks_addresses::<Attached>(&map).await;
}

#[test]
fn test_workflow_reply_uri_policy_traverses_coerced_shapes() {
    let content = |uri: &str| Content::uri(uri, Some("application/pdf")).unwrap();
    let shapes = |uri: &str| {
        let one = Attached {
            attachment: content(uri),
        };
        [
            DataValue::new(one.clone()),
            DataValue::new(vec![one.clone()]),
            DataValue::list(vec![DataValue::new("text".to_owned()), DataValue::new(one)]),
            DataValue::new(Message::new(Role::from("user"), vec![content(uri)])),
        ]
    };
    let policy = UriPolicy::default();
    for value in shapes(FILE) {
        let refused = policy.check_reply(value.data_type(), &value).unwrap_err();
        assert!(refused.message().contains("attachment URI"));
    }
    for value in shapes("https://example.com/file.pdf") {
        policy.check_reply(value.data_type(), &value).unwrap();
    }
    let plain = DataValue::json(json!({"type": "uri", "uri": FILE}));
    policy.check_reply(&Value::data_type(), &plain).unwrap();
}

#[tokio::test]
async fn test_workflow_reply_uri_policy_preserves_application_dicts() {
    let output = json!({"type": "input_image", "image_url": "gs://bucket/not-an-attachment.png"});
    for form in both(output.clone()) {
        let seen = Seen::default();
        let of_flow = Arc::clone(&seen);
        let caller = Flows::new(move || asking::<Value>(&of_flow)).caller();
        let first = caller.say("data").await;
        let reply = vec![result(&calls_of(&first)[0], form)];
        caller.follow(reply, &first).await.complete();
        assert_eq!(seen.lock().unwrap()[0].to_json().unwrap(), output);
    }
}

#[tokio::test]
async fn test_workflow_reply_uri_policy_honors_overrides() {
    let url = json!([{"type": "input_file", "file_url": FILE}]);
    let data = |kind: &str, data: &str| json!([{"type": "input_file", "file_data": format!("data:{kind};base64,{data}")}]);
    let pdf = data("application/pdf", "JVBERg==");
    let text = data("text/plain", "aGVsbG8=");
    let only = |schemes: &[&str]| UriPolicy::only(schemes.iter().copied()).unwrap();
    let cases = [
        (only(&["gs"]), url.clone(), true),
        (UriPolicy::unchecked(), url, true),
        (only(&[]), pdf.clone(), false),
        (only(&["https"]), text.clone(), false),
        (only(&["data"]), pdf, true),
        (only(&["data"]), text, true),
    ];
    for (policy, output, is_accepted) in cases {
        let seen = Seen::default();
        let of_flow = Arc::clone(&seen);
        let flows = Flows::new(move || asking::<Content>(&of_flow));
        let caller = flows.parse(move |request| {
            if is_answer(request) {
                return WorkflowTurn::replies(request.workflow_replies(&policy)?);
            }
            Ok(WorkflowTurn::input(request.input_text()))
        });
        let caller = caller.caller();
        let first = caller.say("attach").await;
        let reply = vec![result(&calls_of(&first)[0], output)];
        let done = caller.follow(reply, &first).await;
        if is_accepted {
            done.complete();
        } else {
            done.assert_wrong("attachment URI");
        }
        assert_eq!(seen.lock().unwrap().len(), usize::from(is_accepted));
    }
}

#[tokio::test]
async fn test_named_conversation_rejects_old_wire_replies_when_core_request_ids_repeat() {
    let caller = Flows::new(|| flow(&review(&Notes::default()))).caller();
    let more = json!({"conversation": "conv_repeated_ids"});
    let replies = |reply: &Reply, output: &str| -> Vec<Value> {
        let ids = calls_of(reply).into_iter();
        ids.map(|id| result(&id, output)).collect()
    };
    let first = caller.send("old question", more.clone()).await;
    let old = replies(&first, "true");
    caller.send(old.clone(), more.clone()).await.complete();
    let next = caller.send("new question", more.clone()).await;
    let new = replies(&next, "false");
    assert!(
        calls_of(&next)
            .iter()
            .all(|id| !calls_of(&first).contains(id))
    );
    let replay = caller.send(old, more.clone()).await;
    replay.assert_wrong("must match its wire ID");
    assert_eq!(replay.answer()["output"], json!([]));
    let accepted = caller.send(new, more).await;
    let said = texts(&accepted.complete());
    assert_eq!(said, ["new question:false", "new question:false"]);
}
