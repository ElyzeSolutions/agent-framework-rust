//! A reader drops the stream, or the program ends. Nobody can work at that moment, so the session must have everything before.

use agent_framework_core::Tool;
use agent_framework_core::types::Content;
use agent_framework_core::types::{JsonMap, Message};
use agent_framework_core::{Session, ToolContext, keys};
use agent_framework_testkit::{
    FakeClient, Inbox, Reply, TestAgent, describe, recorded_results, reloaded, results,
    saved_history, say, update,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

use super::{Strict, call, calls_on, gives, held, read_until, storing};
use crate::endless;

/// The calls that the session has while they run, with `is_started` and the number of results.
fn open_calls(session: &Session) -> Vec<(bool, usize)> {
    let state = session.state().unwrap();
    let Some(batch) = state.get(keys::OPEN_BATCH) else {
        return Vec::new();
    };
    let calls = batch["calls"].as_array().unwrap().iter();
    let facts = calls.map(|call| {
        let results = call["results"].as_array().map_or(0, Vec::len);
        (call["is_started"] == Value::Bool(true), results)
    });
    facts.collect()
}

/// Two tools run together. One has ended when the reader drops the stream. The next run knows its result, says that the effect of the
/// other one is not known, and starts none of them.
#[tokio::test]
async fn a_drop_keeps_the_result_of_the_tool_that_ended() {
    for (conversation, saves_each_call) in [(None, false), (None, true), (Some("resp_1"), false)] {
        let fast = gives("fast", "real");
        let (slow, _started) = endless("slow");
        let after = gives("after", "never").exclusive();
        let calls = vec![call("1", "fast"), call("2", "slow"), call("3", "after")];
        let mut client = FakeClient::new([calls_on(conversation, calls), say("done")]);
        if conversation.is_some() {
            client = storing(client);
        }
        let tools = [fast.clone(), slow.clone(), after.clone()];
        let mut agent = if conversation.is_some() {
            TestAgent::new(&client, &tools)
        } else {
            TestAgent::with_history(&client, &tools).provider(Strict)
        };
        agent.saves_each_call = saves_each_call;
        let session = Session::new();
        let mut stream = agent
            .open(&session, vec![Message::user("go")])
            .await
            .unwrap();
        let expected = [(true, 1), (true, 0), (false, 0)];
        read_until(&mut stream, || open_calls(&session) == expected).await;
        drop(stream);

        let session = reloaded(&session);
        let played = agent.run(&session, ["next"], true).await;
        assert_eq!(played.response().text(), "done");
        let counts = [&fast, &slow, &after].map(Tool::call_count);
        assert_eq!(counts, [1, 1, 0], "no tool runs again");
        let requests = client.requests();
        let last = requests.last().unwrap();
        assert_eq!(last.options.conversation_id.as_deref(), conversation);
        let sent = results(last.messages.visible());
        assert_eq!(sent[0], ("1", "real"));
        assert!(sent[1].1.contains("not known whether"), "{sent:?}");
        assert!(sent[2].1.contains("did not run"), "{sent:?}");
        let mut expected = vec![
            "user:text:go",
            "assistant:function_call:1",
            "assistant:function_call:2",
            "assistant:function_call:3",
            "tool:function_result:1",
            "tool:function_result:2",
            "tool:function_result:3",
            "user:text:next",
        ];
        if conversation.is_some() {
            // The service has the start already.
            expected.drain(..4);
        }
        assert_eq!(describe(last.messages.visible()), expected);
        assert!(!session.contains(keys::OPEN_BATCH));
        assert!(!session.contains(keys::SETTLEMENT));
        if conversation.is_none() {
            expected.push("assistant:text:done");
            assert_eq!(describe(&saved_history(&session)), expected);
        }
    }
}

/// The program dies while a tool runs. What it saved from inside of the tool is enough for the next one.
#[tokio::test]
async fn a_tool_can_save_the_session_and_the_next_program_does_not_run_it_again() {
    for conversation in [None, Some("resp_1")] {
        let session = Session::new();
        let saved = Arc::new(Mutex::new(Vec::new()));
        let (copies, inner) = (Arc::clone(&saved), session.clone());
        let schema = json!({"type": "object"});
        let book = Tool::with_schema("book", "", schema, move |_: JsonMap, _: ToolContext| {
            copies.lock().unwrap().push(reloaded(&inner));
            std::future::ready("booked")
        })
        .exclusive();
        let calls = vec![call("1", "book"), call("2", "book")];
        let client = FakeClient::new([calls_on(conversation, calls), say("done")]);
        let client = if conversation.is_some() {
            storing(client)
        } else {
            client
        };
        let agent = TestAgent::with_history(&client, std::slice::from_ref(&book));
        agent.run(&session, ["go"], false).await.end.unwrap();
        let copies = saved.lock().unwrap().clone();
        assert_eq!(open_calls(&copies[0]), [(true, 0), (false, 0)]);
        assert_eq!(open_calls(&copies[1]), [(true, 1), (true, 0)]);

        let client = FakeClient::new([say("I looked")]);
        let mut next = agent;
        next.client = client.clone();
        next.run(&copies[1], ["what now?"], false)
            .await
            .end
            .unwrap();
        assert_eq!(book.call_count(), 2);
        let requests = client.requests();
        let sent = results(requests[0].messages.visible());
        assert_eq!(sent[0], ("1", "booked"));
        assert!(sent[1].1.contains("not known whether"));
    }
}

/// The reader leaves in the middle of a text, after a tool worked. The text is lost, and the result is not.
#[tokio::test]
async fn a_drop_in_the_middle_of_a_text_keeps_the_results_before_it() {
    for (conversation, saves_each_call) in [(None, false), (None, true), (Some("resp_1"), false)] {
        let lookup = gives("lookup", "found");
        let part = update(vec![Content::text("partial")]);
        let client = FakeClient::new([
            Reply::from(calls_on(conversation, vec![call("1", "lookup")])),
            Reply::Silent(vec![part]),
            say("done").into(),
        ]);
        let client = if conversation.is_some() {
            storing(client)
        } else {
            client
        };
        let mut agent = TestAgent::with_history(&client, std::slice::from_ref(&lookup));
        agent.saves_each_call = saves_each_call;
        let session = Session::new();
        let mut stream = agent
            .open(&session, vec![Message::user("go")])
            .await
            .unwrap();
        read_until(&mut stream, || client.calls() == 2).await;
        drop(stream);

        let session = reloaded(&session);
        let played = agent.run(&session, ["next"], false).await;
        assert_eq!(played.response().text(), "done");
        assert_eq!(lookup.call_count(), 1);
        let requests = client.requests();
        let expected = [
            "user:text:go",
            "assistant:function_call:1",
            "tool:function_result:1",
            "user:text:next",
        ];
        let expected = if conversation.is_some() {
            &expected[2..]
        } else {
            &expected
        };
        assert_eq!(describe(requests[2].messages.visible()), expected);
        assert!(!session.contains(keys::SETTLEMENT));
    }
}

/// Each result that a reader sees is in the session already.
#[tokio::test]
async fn the_session_has_a_result_before_the_reader_sees_it() {
    use futures_util::StreamExt as _;
    for conversation in [None, Some("resp_1")] {
        let calls = vec![call("1", "lookup")];
        let client = FakeClient::new([calls_on(conversation, calls), say("done")]);
        let client = if conversation.is_some() {
            storing(client)
        } else {
            client
        };
        let agent = TestAgent::with_history(&client, &[gives("lookup", "found")]);
        let session = Session::new();
        let mut stream = agent
            .open(&session, vec![Message::user("go")])
            .await
            .unwrap();
        let mut seen = 0;
        while let Some(update) = stream.next().await {
            let update = update.unwrap();
            if update
                .contents
                .iter()
                .any(|one| one.as_function_result().is_some())
            {
                seen += 1;
                let is_kept =
                    recorded_results(&session).len() == 1 || open_calls(&session) == [(true, 1)];
                assert!(is_kept, "{:?}", session.state());
                let id = session.service_id();
                assert_eq!(id.as_ref().and_then(Value::as_str), conversation);
            }
        }
        assert_eq!(seen, 1);
    }
}

/// The source of a late message forgets it when the run took it. So the record has it when the run fails.
#[tokio::test]
async fn a_late_message_is_not_lost_when_the_reader_leaves() {
    let inbox = Inbox::new();
    let (slow, end) = held("slow", "ok");
    let client = FakeClient::new([
        Reply::from(calls_on(None, vec![call("1", "slow")])),
        Reply::Silent(Vec::new()),
        say("done").into(),
    ]);
    let mut agent = TestAgent::with_history(&client, &[slow]);
    agent.late_messages = Some(Arc::new(inbox.clone()));
    let session = Session::new();
    let mut stream = agent
        .open(&session, vec![Message::user("go")])
        .await
        .unwrap();
    read_until(&mut stream, || open_calls(&session) == [(true, 0)]).await;
    inbox.put("m1", Message::user("also this"));
    end.notify_one();
    read_until(&mut stream, || client.calls() == 2).await;
    drop(stream);
    assert_eq!(inbox.acknowledged(), ["m1"]);

    let next = TestAgent::with_history(&client, &[]);
    next.run(&reloaded(&session), ["next"], false)
        .await
        .end
        .unwrap();
    let expected = [
        "user:text:go",
        "assistant:function_call:1",
        "tool:function_result:1",
        "user:text:also this",
        "user:text:next",
    ];
    let requests = client.requests();
    assert_eq!(describe(requests[2].messages.visible()), expected);
}
