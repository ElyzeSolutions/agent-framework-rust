//! Messages arrive while the run works.

use std::sync::Arc;

use agent_framework_core::types::{Content, ErrorKind, Message};
use agent_framework_core::{ChatRequest, Tool};
use agent_framework_engine::{LoopRequest, RunEnd};
use agent_framework_testkit::{
    Events, FakeClient, Inbox, Play, answer, failing_tool, options, partial, say, tool,
};
use serde_json::json;

use super::{call, gives};

fn with_inbox(inbox: &Inbox) -> impl FnOnce(&mut LoopRequest) + use<> {
    let inbox = inbox.clone();
    move |request| request.late_messages = Some(Arc::new(inbox))
}

fn roles(request: &ChatRequest) -> Vec<&str> {
    let messages = request.messages.visible();
    messages.map(|message| message.role.as_str()).collect()
}

/// A tool during which a person writes a message.
fn slow(inbox: &Inbox) -> Tool {
    let inbox = inbox.clone();
    tool("slow", &[], move |_| {
        inbox.put("m1", Message::user("also this"));
        "ok".to_owned()
    })
}

#[tokio::test]
async fn a_message_during_a_tool_goes_behind_its_result() {
    for is_streamed in [false, true] {
        let inbox = Inbox::new();
        let events = Events::new();
        let client = FakeClient::new([answer(vec![call("1", "slow")]), say("done")]);
        let play = Play::new(&client, options(&[slow(&inbox)]))
            .request(with_inbox(&inbox))
            .request(|request| request.observer = Some(Arc::new(events.clone())));
        let played = play.run(is_streamed).await;
        assert_eq!(
            roles(&client.requests()[1]),
            ["user", "assistant", "tool", "user"]
        );
        let messages = &played.response().messages;
        assert_eq!(
            messages.len(),
            4,
            "the message is a part of the new history"
        );
        assert_eq!(messages[2].text(), "also this");
        assert_eq!(inbox.acknowledged(), ["m1"]);
        assert!(inbox.is_closed());
        let names = events.names();
        let taken = names.iter().position(|name| name == "messages taken: m1");
        assert_eq!(names[taken.unwrap() + 1], "model started: Turn");
    }
}

#[tokio::test]
async fn a_message_between_the_answer_and_the_close_gets_an_answer() {
    let inbox = Inbox::new();
    inbox.put_at_close("m1", Message::user("one more thing"));
    let client = FakeClient::new([say("first"), say("second")]);
    let play = Play::new(&client, options(&[])).request(with_inbox(&inbox));
    let answer = play.whole().await.unwrap();
    assert_eq!(answer.end, RunEnd::Answered);
    let texts: Vec<String> = answer.response.messages.iter().map(Message::text).collect();
    assert_eq!(texts, ["first", "one more thing", "second"]);
    assert_eq!(roles(&client.requests()[1]), ["user", "assistant", "user"]);
    assert!(inbox.is_closed());
}

#[tokio::test]
async fn a_message_after_a_limit_stays_with_its_source() {
    let inbox = Inbox::new();
    inbox.put_at_close("m1", Message::user("too late"));
    let client = FakeClient::new([answer(vec![call("1", "work")])]).with_final(say("last"));
    let play = Play::new(&client, options(&[gives("work", "ok")])).request(with_inbox(&inbox));
    let play = play.config(|config| config.limits.model_calls = 1);
    let answer = play.whole().await.unwrap();
    assert!(matches!(answer.end, RunEnd::Limited(_)));
    assert_eq!((client.calls(), inbox.waiting()), (2, 1));
    assert_eq!(inbox.acknowledged(), [""; 0]);
}

#[tokio::test]
async fn a_pause_does_not_close_the_source() {
    let inbox = Inbox::new();
    let host = Tool::declaration("host", "", json!({"type": "object"}));
    let client = FakeClient::new([answer(vec![call("1", "host")])]);
    let play = Play::new(&client, options(&[host])).request(with_inbox(&inbox));
    assert_eq!(play.whole().await.unwrap().end, RunEnd::Paused);
    assert!(!inbox.is_closed());
}

#[tokio::test]
async fn a_failed_run_says_which_messages_it_had() {
    let inbox = Inbox::new();
    let error = agent_framework_core::types::Error::new(ErrorKind::ChatClient, "down");
    let client = FakeClient::new([answer(vec![call("1", "slow")])]).then(error);
    let tools = [slow(&inbox), failing_tool("other", "")];
    let play = Play::new(&client, options(&tools)).request(with_inbox(&inbox));
    let made = partial(&play.whole().await.unwrap_err());
    let kinds: Vec<&str> = made
        .messages
        .iter()
        .flat_map(|message| &message.contents)
        .map(Content::type_name)
        .collect();
    assert_eq!(kinds, ["function_call", "function_result", "text"]);
    assert_eq!(inbox.acknowledged(), ["m1"]);
}
