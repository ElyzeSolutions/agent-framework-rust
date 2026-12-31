//! A person stops a run or its reader goes away, and the agent keeps the question and the half answer.

use agent_framework_core::types::{Content, Message};
use agent_framework_core::{AgentExt, StopToken};
use agent_framework_security::{LabelTracker, PolicyEnforcer, SecureAgent};
use agent_framework_testkit::{FakeClient, Reply, in_time, say, update};
use futures_util::StreamExt as _;
use serde_json::json;

use super::{Talk, calls, tool};

/// The model reads a value, says a half answer and is silent. The answer is the conversation in the next turn.
async fn next_turn(is_trusted: bool, is_stopped: bool) -> Talk {
    let policy = if is_trusted {
        json!({"source_integrity": "trusted"})
    } else {
        json!({})
    };
    let (source, _) = tool("read", policy, "value");
    let client = FakeClient::new([
        Reply::from(calls("read", json!({}))),
        Reply::Silent(vec![update(vec![Content::text("half")])]),
        Reply::from(say("done")),
    ]);
    let secure = LabelTracker::new().show_untrusted();
    let secure = SecureAgent::new(secure, PolicyEnforcer::new());
    let talk = Talk::with(client, secure).tool(&source);
    let mut talk = talk.build(|agent| agent.save_stopped_runs(true));
    let agent = talk.agent.clone().build().unwrap();
    let stop = StopToken::new();
    let run = agent.run("one").session(&talk.session).stop(&stop);
    let mut stream = run.stream();
    while in_time(stream.next()).await.unwrap().unwrap().text() != "half" {}
    if is_stopped {
        stop.stop("the button");
        in_time(stream.finish()).await.unwrap_err();
    } else {
        drop(stream);
    }
    talk.restart();
    talk.say("two").await;
    let requests = talk.client.requests();
    let texts = requests.last().unwrap().messages.visible();
    let texts: Vec<String> = texts.map(Message::text).collect();
    assert!(texts.iter().any(|text| text.starts_with("half")));
    talk
}

#[tokio::test]
async fn a_stopped_run_leaves_the_conversation_as_trusted_as_it_was() {
    for is_trusted in [true, false] {
        for is_stopped in [true, false] {
            let talk = next_turn(is_trusted, is_stopped).await;
            let case = (is_trusted, is_stopped);
            assert_eq!(talk.label().is_trusted(), is_trusted, "{case:?}");
        }
    }
}
