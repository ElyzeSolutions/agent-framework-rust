//! The stored conversation: thoughts, and what the person answered.

use agent_framework_ag_ui::{AgUiWorkflow, MemorySnapshots};
use agent_framework_core::types::Message;
use agent_framework_workflows::{Executor, Workflow, WorkflowBuilder};
use std::sync::Arc;

use super::{OWNER, named, of_person, store};
use crate::support::workflow::{Dict, Open, answers, dict, starts, storage};
use crate::support::*;

/// `_HitlMessageRequestExecutor`: asks for messages of the person.
fn asks_messages() -> Workflow {
    let executor = starts("message_request_executor", |ctx| async move {
        let question = dict(&json!({"prompt": "Need user follow-up"}));
        ctx.ask_with_id::<_, Vec<Message>>("handoff-user-input", question);
        Ok(())
    });
    let answer = |_: Dict, answer: Vec<Message>, ctx: Open| async move {
        ctx.output(format!("Captured response: {}", answer[0].text()));
        Ok(())
    };
    named(executor.on_answer(answer))
}

/// The person answers with this text, after `stored` became the stored conversation. Gives all messages of the person.
async fn after_answer(stored: &Value, sent: &Value, words: &str) -> Value {
    let store = store();
    let runner =
        AgUiWorkflow::new(asks_messages()).shared_snapshots(Arc::<MemorySnapshots>::clone(&store));
    let runner = runner.checkpoints(storage());
    let start = json!({"messages": [{"id": "user-1", "role": "user", "content": "start"}]});
    no_error(&OWNER.send(&runner, &start).await);
    keep(&*store, "scope-a", "thread-a", &json!({"messages": stored})).await;

    let answer = json!([{"role": "user", "contents": said(words)}]);
    let input = answers(&json!("handoff-user-input"), &answer);
    let input = joined(&[input, json!({"messages": sent})]);
    no_error(&OWNER.send(&runner, &input).await);
    each(&of_person(&store, OWNER).await, "content")
}

/// A conversation in which the person said "yes" already.
fn with_yes() -> Value {
    json!([
        {"id": "user-1", "role": "user", "content": "start"},
        {"id": "assistant-1", "role": "assistant", "content": "confirm?"},
        {"id": "user-yes-1", "role": "user", "content": "yes"},
        {"id": "assistant-2", "role": "assistant", "content": "confirm again?"},
    ])
}

#[tokio::test]
async fn test_workflow_snapshot_preserves_streamed_reasoning() {
    let thinker = starts("thinker", |ctx| async move {
        ctx.output("Weighing the options...".to_owned());
        ctx.send("go".to_owned());
        Ok(())
    });
    let thinker = thinker.build().unwrap();
    let finalizer = Executor::builder("finalizer").on(|_: String, ctx: Open| async move {
        ctx.output("Final answer.".to_owned());
        Ok(())
    });
    let finalizer = finalizer.build().unwrap();
    let workflow = WorkflowBuilder::new(&thinker)
        .output_from([&finalizer])
        .intermediate_from([&thinker])
        .edge(&thinker, &finalizer)
        .build()
        .unwrap();
    let store: Arc<MemorySnapshots> = store();
    let runner =
        AgUiWorkflow::new(workflow).shared_snapshots(Arc::<MemorySnapshots>::clone(&store));
    let events = OWNER.start(&runner).await;
    no_error(&events);
    let thoughts = each(&of_type(&events, "REASONING_MESSAGE_CONTENT"), "delta");
    assert!(has(thoughts, "Weighing the options..."));

    let messages = kept(&*store, "scope-a", "thread-a").await["messages"].clone();
    let of_role = |role: &str| -> Value {
        let own = items(&messages).filter(|one| one["role"] == role);
        own.map(|one| one["content"].clone()).collect()
    };
    assert_eq!(of_role("reasoning"), json!(["Weighing the options..."]));
    assert_eq!(of_role("assistant"), json!(["Final answer."]));
}

#[tokio::test]
async fn test_workflow_hitl_resume_persists_user_text_in_thread_snapshot() {
    let stored = json!([
        {"id": "user-1", "role": "user", "content": "start"},
        {"id": "assistant-1", "role": "assistant", "content": "Need more detail"},
    ]);
    let words = "Please ship a replacement instead.";
    let found = after_answer(&stored, &json!([]), words).await;
    assert_eq!(found, json!(["start", words]));
}

#[tokio::test]
async fn test_workflow_hitl_resume_keeps_repeated_yes_on_empty_messages() {
    let found = after_answer(&with_yes(), &json!([]), "yes").await;
    assert_eq!(found, json!(["start", "yes", "yes"]));
}

#[tokio::test]
async fn test_workflow_hitl_resume_keeps_yes_when_messages_replay_prior_yes() {
    let prior = with_yes();
    let without_ids: Value = items(&prior)
        .map(|one| json!({"role": one["role"], "content": one["content"]}))
        .collect();
    for sent in [&prior, &without_ids] {
        let found = after_answer(&prior, sent, "yes").await;
        assert_eq!(found, json!(["start", "yes", "yes"]));
    }
}

#[tokio::test]
async fn test_workflow_hitl_resume_preserves_typed_message_id() {
    fn asks_two_times() -> Workflow {
        let executor = starts("typed-request", |ctx| async move {
            ctx.ask_with_id::<_, Vec<Message>>("first-input", "first".to_owned());
            Ok(())
        });
        let answer = |question: String, answer: Vec<Message>, ctx: Open| async move {
            assert_eq!(answer.len(), 1);
            if question == "first" {
                ctx.ask_with_id::<_, Vec<Message>>("second-input", "second".to_owned());
            } else {
                ctx.output("Done".to_owned());
            }
            Ok(())
        };
        named(executor.on_answer(answer))
    }
    let start = json!({"id": "start", "role": "user", "content": "start"});
    let current = json!({"id": "typed-reply", "role": "user", "content": "yes"});
    for sent in [json!([]), json!([start, current])] {
        let store = store();
        let runner = AgUiWorkflow::new(asks_two_times())
            .shared_snapshots(Arc::<MemorySnapshots>::clone(&store));
        no_error(&OWNER.send(&runner, &json!({"messages": [start]})).await);
        let reply = json!([{"role": "user", "contents": said("yes"), "message_id": "typed-reply"}]);
        let input = answers(&json!("first-input"), &reply);
        let input = joined(&[input, json!({"messages": sent})]);
        no_error(&OWNER.send(&runner, &input).await);
        let own = of_person(&store, OWNER).await;
        assert_eq!(own, json!([start, current]));

        let all = kept(&*store, "scope-a", "thread-a").await["messages"].clone();
        let reply = json!([{"role": "user", "contents": said("next"), "message_id": "next"}]);
        let input = answers(&json!("second-input"), &reply);
        let input = joined(&[input, json!({"messages": all})]);
        no_error(&OWNER.send(&runner, &input).await);
        let own = of_person(&store, OWNER).await;
        assert_eq!(each(&own, "content"), json!(["start", "yes", "next"]));
        assert_eq!(own[1], current);
    }
}
