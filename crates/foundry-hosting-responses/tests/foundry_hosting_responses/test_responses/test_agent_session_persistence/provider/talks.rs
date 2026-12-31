//! Work at the service in a conversation with a name.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, Content, Message};
use agent_framework_engine::pending_approvals;
use agent_framework_testkit::Act;
use serde_json::{Value, json};

use super::{
    CLAIM, COMMITTED, ID, TALK, THREAD, TOKEN, Work, assert_done, assert_failed, begun, is_first,
    keep_thread, later, say, session, start, texts,
};
use crate::support::cites::assistant;
use crate::support::content;
use crate::support::crash::crash;

fn in_talk() -> Value {
    json!({"conversation": TALK})
}

/// Loses a server at the first moment when `is_time` is true.
async fn lose(work: &Work, is_time: impl Fn(&Work) -> bool + Send + 'static) {
    let seen = work.clone();
    let caller = work.clone();
    let work = move || async move { start(&caller.caller(), in_talk()).await };
    crash(work, move || is_time(&seen)).await;
}

fn question() -> Content {
    content(json!({
        "type": "function_approval_request",
        "id": "apr_test",
        "function_call": {
            "type": "function_call", "call_id": "call_1", "name": "delete_file", "arguments": "{\"path\": \"/foo\"}",
        },
    }))
}

/// The number of the question that is open now.
fn occurrence(work: &Work) -> Option<Value> {
    let head = work.sessions.get(TALK)?;
    let open = pending_approvals(&head).unwrap();
    let question = open.get("apr_test")?;
    let properties = question.additional_properties.iter();
    let mut marks = properties.filter(|(name, _)| name.contains("occurrence"));
    marks.next().map(|(_, mark)| mark.clone())
}

#[tokio::test(start_paused = true)]
async fn test_provider_recovery_republishes_approval_without_losing_conversation_claim() {
    let work = Work::new(Act::decide(|request| {
        if is_first(request) {
            return say(begun());
        }
        keep_thread(request);
        crate::support::ask_in(session(request), &[question()]);
        say(AgentResponse::new(vec![assistant(vec![question()])]))
    }));
    work.sessions
        .hang_after(|name, session| name == TALK && session.to_string().contains("apr_test"));
    lose(&work, |work| occurrence(work).is_some()).await;
    assert_eq!(work.head(CLAIM), Some(json!(ID)));
    let before = occurrence(&work);
    let answer = work.caller().until_done(ID).await;
    assert_done(&answer);
    let kinds = crate::support::types(answer["output"].as_array().unwrap()).len();
    assert_eq!(kinds, 1);
    assert_eq!(work.agent.requests().len(), 2);
    assert_eq!(work.head(CLAIM), None);
    assert_eq!(occurrence(&work), before);
}

#[tokio::test(start_paused = true)]
async fn test_provider_recovery_retains_named_conversation_claim() {
    for is_stolen in [false, true] {
        let work = Work::new(later(texts("done")));
        lose(&work, Work::has_token).await;
        assert_eq!(work.head(CLAIM), Some(json!(ID)));
        if is_stolen {
            let head = work.sessions.get(TALK).unwrap();
            head.set(CLAIM, "another-response".to_owned());
            work.sessions.put(TALK, &head);
        }
        let answer = work.caller().until_done(ID).await;
        assert!(!answer.to_string().contains(TOKEN));
        if is_stolen {
            assert_failed(&answer, "claim is no longer held");
            assert_eq!(work.head(CLAIM), Some(json!("another-response")));
            assert_eq!(work.agent.requests().len(), 1);
            continue;
        }
        assert_done(&answer);
        assert_eq!(work.agent.requests().len(), 2);
        assert_eq!(work.head(CLAIM), None);
        let head = work.sessions.get(TALK).unwrap();
        assert_eq!(head.service_id(), Some(json!(THREAD)));
    }
}

#[tokio::test(start_paused = true)]
async fn test_provider_recovery_after_conversation_head_commit() {
    for change in [None, Some(CLAIM), Some(COMMITTED)] {
        let work = Work::new(later(texts("done")));
        // The end of the conversation is saved, and the end of the answer is not.
        let store = Arc::clone(&work.store);
        let broken = crate::support::stores::Faulty::frozen(store);
        let first = Work {
            store: Arc::new(broken),
            ..work.clone()
        };
        lose(&first, |work| work.head(COMMITTED).is_some()).await;
        assert_eq!(work.head(CLAIM), None);
        assert_eq!(work.head(COMMITTED), Some(json!(ID)));
        assert_eq!(work.state().unwrap()["completed"], true);
        assert_eq!(work.agent.requests().len(), 2);
        if let Some(name) = change {
            let head = work.sessions.get(TALK).unwrap();
            head.set(name, "newer-response".to_owned());
            work.sessions.put(TALK, &head);
        }
        let answer = work.caller().until_done(ID).await;
        assert!(!answer.to_string().contains(TOKEN));
        // The service gets no question again.
        assert_eq!(work.agent.requests().len(), 2);
        if let Some(name) = change {
            assert_failed(&answer, "claim is no longer held");
            assert_eq!(work.head(name), Some(json!("newer-response")));
            continue;
        }
        assert_done(&answer);
        let output = answer["output"].as_array().unwrap();
        assert_eq!(output.len(), 1);
        assert_eq!(output[0]["content"][0]["text"], "done");
        assert_eq!(work.head(COMMITTED), Some(json!(ID)));
    }
}

/// The next turn goes on in the same conversation at the service.
#[tokio::test(start_paused = true)]
async fn a_conversation_goes_on_after_work_at_the_service() {
    let work = Work::new(Act::decide(|request| {
        keep_thread(request);
        let texts = texts("done");
        crate::support::both(crate::support::updates_of(texts.messages.clone()), texts)
    }));
    assert_done(&work.run(in_talk()).await);
    let caller = crate::support::Caller::local(work.host());
    let more = json!({"conversation": TALK, "store": true});
    caller.say_with("next", false, more).await.complete();
    let last = work.agent.requests().pop().unwrap();
    assert_eq!(last.input, vec![Message::user("next")]);
}
