//! The observer sees each step, and it can stop the run.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{RunEvent, Session};
use agent_framework_testkit::{
    Events, FakeClient, Play, answer, failing_tool, options, partial, results, say,
};

use super::{call, gives, with_conversation};

#[tokio::test]
async fn it_sees_each_step_in_order() {
    let client = FakeClient::new([
        answer(vec![call("1", "good"), call("2", "bad"), call("3", "gone")]),
        say("done"),
    ]);
    let events = Events::new();
    let tools = [gives("good", "ok"), failing_tool("bad", "no")];
    let play = Play::new(&client, options(&tools)).config(|config| config.is_parallel = false);
    let play = play.request(|request| request.observer = Some(Arc::new(events.clone())));
    play.whole().await.unwrap();
    let expected = [
        "model started: Turn",
        "model ended: 3 calls",
        "tool started: good",
        "tool ended: Completed",
        "tool started: bad",
        "tool ended: Failed",
        "tool started: gone",
        "tool ended: Refused",
        "model started: Turn",
        "model ended: 0 calls",
    ];
    assert_eq!(events.names(), expected);
}

#[tokio::test]
async fn it_hears_of_each_change_of_the_session() {
    let client = FakeClient::new([with_conversation(say("done"), "conversation")]);
    let events = Events::new();
    let play = Play::new(&client, options(&[])).session(&Session::new());
    let play = play.request(|request| request.observer = Some(Arc::new(events.clone())));
    play.whole().await.unwrap();
    assert_eq!(events.names().last().unwrap(), "session changed");
}

#[tokio::test]
async fn it_can_stop_the_run_before_a_tool_runs() {
    let client = FakeClient::new([
        answer(vec![call("1", "first"), call("2", "second")]),
        say("never"),
    ]);
    let events = Events::new().stop_when(|event| match event {
        RunEvent::ToolStarted { name, .. } if name == "second" => {
            Some(Error::new(ErrorKind::Tool, "too expensive"))
        }
        _ => None,
    });
    let (first, second) = (gives("first", "one"), gives("second", "two"));
    let tools = [first.clone(), second.clone()];
    let play = Play::new(&client, options(&tools)).config(|config| config.is_parallel = false);
    let play = play.request(|request| request.observer = Some(Arc::new(events.clone())));
    let error = play.whole().await.unwrap_err();
    assert!(error.to_string().contains("too expensive"));
    assert_eq!((first.call_count(), second.call_count()), (1, 0));
    assert_eq!(client.calls(), 1);
    let made = partial(&error);
    let results = results(&made.messages);
    assert_eq!(results.len(), 2, "each call has a result");
    assert_eq!(results[0], ("1", "one"));
}
