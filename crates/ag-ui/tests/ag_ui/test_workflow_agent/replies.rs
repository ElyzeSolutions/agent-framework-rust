//! A person answers with texts and media. The stored conversation has them one time, in the form of the protocol.

use agent_framework_ag_ui::{AgUiWorkflow, MemorySnapshots};
use agent_framework_core::types::{Content, ContentKind};
use agent_framework_workflows::InMemoryCheckpointStorage;
use agent_framework_workflows::{ExecutorBuilder, Workflow, WorkflowData};
use std::sync::Arc;

use super::{By, named, of_person, store};
use crate::support::workflow::{Dict, Open, answers, from_checkpoint, starts, storage, waiting};
use crate::support::*;

const BY: By = By(Some("scope"), Some("content-thread"));

/// How the program runs: one instance, one for each thread, or a start of the program between the question and the answer.
const MODES: [&str; 3] = ["live", "factory", "cold-checkpoint"];

/// Asks for an answer of the type `A`, and writes it down as JSON.
fn asks<A: WorkflowData + serde::Serialize>(handled: &Ran, id: &'static str) -> ExecutorBuilder {
    let handled = handled.clone();
    let executor = starts("content-requester", move |ctx| async move {
        ctx.ask_with_id::<_, A>(id, "Send a reply".to_owned());
        Ok(())
    });
    executor.on_answer(move |_: String, answer: A, ctx: Open| {
        handled.log(dumps(&json!(answer)));
        ctx.output("Reply received".to_owned());
        async { Ok(()) }
    })
}

/// A runner that builds its workflow with this function.
fn runner(mode: &str, build: impl Fn() -> Workflow + Send + Sync + 'static) -> AgUiWorkflow {
    if mode.contains("factory") {
        return AgUiWorkflow::per_thread(move |_| Ok(build()));
    }
    AgUiWorkflow::new(build())
}

/// The messages of the person after the first one, and the same from a screen that opens the conversation again.
async fn replies(runner: &AgUiWorkflow, store: &MemorySnapshots, by: By) -> Value {
    let own = slice(&of_person(store, by).await, 1..);
    let events = by.send(runner, &json!({"messages": []})).await;
    let shown = messages_in(&events);
    let shown: Value = items(&shown)
        .filter(|one| one["role"] == "user")
        .skip(1)
        .map(|one| one["id"].clone())
        .collect();
    assert_eq!(shown, each(&own, "id"));
    own
}

async fn check_content(mode: &str, is_list: bool, parts: &Value, expected: &Value) {
    let handled = Ran::new();
    let log = handled.clone();
    let build = move || {
        named(if is_list {
            asks::<Vec<Content>>(&log, "content-input")
        } else {
            asks::<Content>(&log, "content-input")
        })
    };
    let (store, storage) = (store(), storage());
    let start = || {
        let runner =
            runner(mode, build.clone()).shared_snapshots(Arc::<MemorySnapshots>::clone(&store));
        runner.checkpoints(Arc::<InMemoryCheckpointStorage>::clone(&storage))
    };
    let mut runner = start();
    let events = BY.start(&runner).await;
    no_error(&events);
    assert_eq!(interrupts_in(&events)[0]["id"], "content-input");

    // A screen sends the answer as text, with a field that is not for the conversation.
    let mut sent = parts.clone();
    sent[0]["raw_representation"] = json!({"private": "not-chat-history"});
    let sent = if is_list { sent } else { sent[0].clone() };
    let mut input = answers(&json!("content-input"), &json!(dumps(&sent)));
    if mode == "cold-checkpoint" {
        let checkpoint = waiting(&storage, "workflow").await;
        input = from_checkpoint(input, &json!(checkpoint.checkpoint_id));
        runner = start();
    }
    no_error(&BY.send(&runner, &input).await);
    assert_eq!(handled.all().len(), 1);
    let got: Value = serde_json::from_str(&handled.all()[0]).unwrap();
    let got = if is_list { got } else { json!([got]) };
    let typed: Vec<Content> = serde_json::from_value(parts.clone()).unwrap();
    assert_eq!(got, json!(typed));

    let own = replies(&runner, &store, BY).await;
    assert_eq!(each(&own, "content"), *expected, "{mode}");
    for message in items(&own) {
        assert_eq!(object(message).len(), 3);
        assert!(is_filled(&message["id"]));
    }
    assert_eq!(handled.all().len(), 1);
}

#[tokio::test]
async fn test_workflow_hitl_content_reply_survives_snapshot_hydration() {
    let part = |text: &str| json!({"type": "text", "text": text});
    let png = "https://example.com/reply.png";
    let image = json!({"type": "uri", "uri": png, "media_type": "image/png"});
    let audio = json!({
        "type": "data",
        "uri": "data:audio/wav;base64,YXVkaW8=",
        "media_type": "audio/wav",
    });
    let control = call("refund", "control-call", json!({"amount": 5}));
    let shown_audio = json!({"type": "binary", "mimeType": "audio/wav", "data": "YXVkaW8="});
    let shown_image = json!([
        part("approved"),
        {"type": "binary", "mimeType": "image/png", "url": png},
        part(" after"),
    ]);
    let cases = [
        (false, json!([part("approved")]), json!(["approved"])),
        (
            true,
            json!([part("approved"), part(" again")]),
            json!(["approved again"]),
        ),
        (
            true,
            json!([part("approved"), image, part(" after")]),
            json!([shown_image]),
        ),
        (false, json!([audio]), json!([[shown_audio]])),
        (false, json!([control]), json!([])),
        (
            true,
            json!([control, part("approved")]),
            json!(["approved"]),
        ),
    ];
    for mode in MODES {
        for (is_list, parts, expected) in &cases {
            check_content(mode, *is_list, parts, expected).await;
        }
    }
}

#[tokio::test]
async fn test_workflow_hitl_resume_dedupes_normalized_current_turn_content() {
    let png = "https://example.com/image.png";
    let wav = json!({"type": "base64", "value": "YWJj", "mimeType": "audio/wav"});
    let cases = [
        (json!([{"type": "input_text", "text": "yes"}]), json!("yes")),
        (
            json!([
                {"type": "input_text", "text": "Before"},
                {"type": "image", "source": {"type": "url", "value": png, "mimeType": "image/png"}},
                {"type": "text", "text": "After"},
            ]),
            json!([
                {"type": "text", "text": "Before"},
                {"type": "binary", "url": png, "mimeType": "image/png"},
                {"type": "text", "text": "After"},
            ]),
        ),
        (
            json!([{"type": "audio", "source": wav}]),
            json!([{"type": "binary", "data": "YWJj", "mimeType": "audio/wav"}]),
        ),
    ];
    for (parts, content) in &cases {
        for id in [
            None,
            Some("client-reply"),
            Some("resume-1"),
            Some("resume-2"),
        ] {
            check_overlap(id, parts, content).await;
        }
    }
}

/// The client sends one of two answers also as a message.
async fn check_overlap(client_id: Option<&str>, parts: &Value, content: &Value) {
    let handled = Ran::new();
    let store = store();
    let workflow = named(asks::<Vec<Dict>>(&handled, "user-input"));
    let runner =
        AgUiWorkflow::new(workflow).shared_snapshots(Arc::<MemorySnapshots>::clone(&store));
    let start = json!({"id": "start", "role": "user", "content": "start"});
    no_error(&BY.send(&runner, &json!({"messages": [start]})).await);
    // The same words in an earlier turn stand for none of the two answers.
    let before = json!({"id": "prior-reply", "role": "user", "content": content});
    let stored = json!({"messages": [start, before]});
    keep(&*store, "scope", "content-thread", &stored).await;

    let mut own = json!({"role": "user", "content": parts});
    if let Some(id) = client_id {
        own["id"] = json!(id);
    }
    let answer = |id: &str| json!({"id": id, "role": "user", "contents": parts});
    let both = json!([answer("resume-1"), answer("resume-2")]);
    let prior = json!({"id": "prior-reply", "role": "user", "content": parts});
    let input = answers(&json!("user-input"), &both);
    let input = joined(&[input, json!({"messages": [start, prior, own]})]);
    no_error(&BY.send(&runner, &input).await);
    assert_eq!(handled.all().len(), 1);
    let got: Value = serde_json::from_str(&handled.all()[0]).unwrap();
    assert_eq!(got, both);

    let all = of_person(&store, BY).await;
    let texts = each(&all, "content");
    assert_eq!(texts, json!(["start", content, content, content]));
    assert_eq!(all[1]["id"], "prior-reply");
    if let Some(id) = client_id {
        assert_eq!(all[2]["id"], id);
    }
    let is_second = client_id == Some("resume-2");
    let left = if is_second { "resume-1" } else { "resume-2" };
    assert_eq!(all[3]["id"], left);
    replies(&runner, &store, BY).await;
    assert_eq!(handled.all().len(), 1);
}

#[tokio::test]
async fn test_workflow_hitl_resume_persists_media_only_contents_for_replay() {
    let handled = Ran::new();
    let store = store();
    let runner = AgUiWorkflow::new(named(asks::<Dict>(&handled, "media-input")));
    let runner = runner.shared_snapshots(Arc::<MemorySnapshots>::clone(&store));
    no_error(&BY.start(&runner).await);
    let wav = json!({"type": "base64", "value": "YWJj", "mimeType": "audio/wav"});
    let contents = json!([{"type": "audio", "source": wav}]);
    let reply = json!({"id": "media-reply", "role": "user", "contents": contents});
    let input = answers(&json!("media-input"), &reply);
    no_error(&BY.send(&runner, &input).await);

    let own = of_person(&store, BY).await;
    let own = items(&own).find(|one| one["id"] == "media-reply").unwrap();
    let expected = json!([{"type": "binary", "data": "YWJj", "mimeType": "audio/wav"}]);
    assert_eq!(own["content"], expected);
    let read = read(&json!([own]));
    let read = &read[0]["contents"][0];
    assert_eq!(read["type"], "data");
    assert_eq!(read["uri"], "data:audio/wav;base64,YWJj");
    assert_eq!(read["media_type"], "audio/wav");
}

/// Asks in one of three ways. The workflow takes only the good answer.
fn asks_decision(kind: &str, handled: &Ran) -> Workflow {
    let handled = handled.clone();
    match kind {
        "content-approval" => {
            let question = workflow::approval("reply-1", "refund", "call-1", &json!({"amount": 5}));
            let executor = starts("requester", move |ctx| {
                ctx.ask_with_id::<_, Content>("reply-1", question.clone());
                async { Ok(()) }
            });
            named(
                executor.on_answer(move |_: Content, answer: Content, ctx: Open| {
                    let is_yes =
                        matches!(&answer.kind, ContentKind::ApprovalResponse(it) if it.approved);
                    assert!(is_yes);
                    handled.log("yes");
                    ctx.output("Decision processed".to_owned());
                    async { Ok(()) }
                }),
            )
        }
        "bool-approval" => named(asks::<bool>(&handled, "reply-1")),
        _ => named(asks::<String>(&handled, "reply-1")),
    }
}

async fn check_decision(mode: &str, kind: &'static str) {
    let handled = Ran::new();
    let (store, storage) = (store(), storage());
    let start = || {
        let log = handled.clone();
        let runner = runner(mode, move || asks_decision(kind, &log));
        let runner = runner.shared_snapshots(Arc::<MemorySnapshots>::clone(&store));
        runner.checkpoints(Arc::<InMemoryCheckpointStorage>::clone(&storage))
    };
    let mut runner = start();
    let events = BY.start(&runner).await;
    no_error(&events);
    let asked = &interrupts_in(&events)[0]["metadata"]["agent_framework"]["value"];
    // A decision can come as text. The conversation must not get that text.
    let value = match kind {
        "content-approval" => dumps(&json!({
            "type": "function_approval_response",
            "id": "reply-1",
            "approved": true,
            "function_call": asked["function_call"],
        })),
        "bool-approval" => "true".to_owned(),
        _ => "approved".to_owned(),
    };
    let is_restore = mode.ends_with("restore");
    let mut input = answers(&json!("reply-1"), &json!(value));
    if is_restore {
        input = json!({"messages": []});
    }
    if mode.starts_with("cold") {
        let checkpoint = waiting(&storage, "workflow").await;
        input = from_checkpoint(input, &json!(checkpoint.checkpoint_id));
        runner = start();
    }
    let events = BY.send(&runner, &input).await;
    no_error(&events);
    if is_restore {
        assert_eq!(each(&interrupts_in(&events), "id"), json!(["reply-1"]));
    }
    let count = usize::from(!is_restore);
    assert_eq!(handled.all().len(), count, "{mode} {kind}");
    let words = each(&replies(&runner, &store, BY).await, "content");
    let has_words = kind == "text" && !is_restore;
    let expected = if has_words {
        json!(["approved"])
    } else {
        json!([])
    };
    assert_eq!(words, expected, "{mode} {kind}");
    assert_eq!(handled.all().len(), count);
}

#[tokio::test]
async fn test_workflow_snapshot_uses_validated_resume_responses() {
    let restores = ["cold-restore", "cold-factory-restore"];
    for mode in MODES.into_iter().chain(restores) {
        for kind in ["content-approval", "bool-approval", "text"] {
            check_decision(mode, kind).await;
        }
    }
}
