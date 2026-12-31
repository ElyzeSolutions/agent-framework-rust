//! A person or the host answered, and the run that has the answers ends in the middle. The answers are used up, so the session must
//! know what became of each call.

use agent_framework_core::types::{Content, ErrorKind, JsonMap, Message, Role};
use agent_framework_core::{Session, StopToken, Tool, ToolCall, ToolError, from_fn, keys};
use agent_framework_engine::answer_to;
use agent_framework_testkit::{
    FakeClient, Fault, Played, Reply, TestAgent, contents, describe, in_time, recorded_results,
    reloaded, results, say, tool,
};
use serde_json::json;

use super::{Strict, call, calls_on, gives, held, read_until, storing, with_conversation};
use crate::endless;

const REFUSED: &str = "Error: Tool call invocation was rejected by user.";

fn host() -> Tool {
    Tool::declaration("host", "", json!({"type": "object"}))
}

/// The answers of a person to these requests.
fn decided(requests: &[Content], is_yes: bool) -> Message {
    let answers = requests.iter();
    let answers = answers.map(|request| request.to_approval_response(is_yes).unwrap());
    Message::new(Role::USER, answers.collect())
}

fn asked(played: &Played) -> Vec<Content> {
    let parts = contents(&played.response().messages).into_iter();
    let requests = parts.filter(|content| content.as_approval_request().is_some());
    requests.cloned().collect()
}

/// The result of the host for its call.
fn from_host(played: &Played) -> Message {
    let mut parts = contents(&played.response().messages).into_iter();
    let call = parts.find(|one| one.user_input_request && one.as_function_call().is_some());
    Message::tool(vec![answer_to(call.unwrap(), "from the host").unwrap()])
}

/// An agent with a history of its own, or on a service that keeps the conversation.
fn agent_on(conversation: Option<&str>, client: FakeClient, tools: &[Tool]) -> TestAgent {
    if conversation.is_some() {
        TestAgent::new(&storing(client), tools)
    } else {
        TestAgent::with_history(&client, tools).provider(Strict)
    }
}

/// The result of each call in the last request.
fn last_sent(agent: &TestAgent) -> Vec<(String, String)> {
    let request = agent.client.requests().pop().unwrap();
    let sent = results(request.messages.visible()).into_iter();
    let sent = sent.map(|(call_id, text)| (call_id.to_owned(), text.to_owned()));
    sent.collect()
}

/// Python loses the call: the approval is used up, and nothing says what became of it.
#[tokio::test]
async fn a_drop_during_an_approved_tool_leaves_a_result_for_its_call() {
    for conversation in [None, Some("resp_1")] {
        let (slow, _started) = endless("slow");
        let slow = slow.needs_approval();
        let refused = gives("refused", "never").needs_approval();
        let calls = vec![call("1", "slow"), call("2", "refused")];
        let client = FakeClient::new([calls_on(conversation, calls), say("done")]);
        let agent = agent_on(conversation, client, &[slow.clone(), refused.clone()]);
        let session = Session::new();
        let paused = agent.run(&session, ["go"], true).await;
        let requests = asked(&paused);
        let mut answers = decided(&requests[..1], true);
        answers
            .contents
            .extend(decided(&requests[1..], false).contents);
        let input = vec![answers];
        let mut stream = agent.open(&session, input.clone()).await.unwrap();
        read_until(&mut stream, || slow.call_count() == 1).await;
        drop(stream);

        let session = reloaded(&session);
        let again = agent.run(&session, input, true).await;
        assert_eq!(again.response().text(), "done");
        assert_eq!((slow.call_count(), refused.call_count()), (1, 0));
        let sent = last_sent(&agent);
        assert_eq!(sent.len(), 2);
        assert!(sent[0].1.contains("not known whether"), "{sent:?}");
        assert_eq!(sent[1], ("2".to_owned(), REFUSED.to_owned()));
        assert!(!session.contains(keys::OPEN_BATCH));
        assert!(!session.contains(keys::SETTLEMENT));
    }
}

/// No tool ran, and still the calls need their results.
#[tokio::test]
async fn a_drop_after_a_refusal_keeps_the_refusal() {
    for conversation in [None, Some("resp_1")] {
        let guarded = gives("guarded", "never").needs_approval();
        let client = FakeClient::new([
            Reply::from(calls_on(conversation, vec![call("1", "guarded")])),
            Reply::Silent(Vec::new()),
            say("done").into(),
        ]);
        let agent = agent_on(conversation, client, std::slice::from_ref(&guarded));
        let session = Session::new();
        let paused = agent.run(&session, ["go"], true).await;
        let input = vec![decided(&asked(&paused), false)];
        let mut stream = agent.open(&session, input).await.unwrap();
        read_until(&mut stream, || agent.client.calls() == 2).await;
        drop(stream);

        let session = reloaded(&session);
        agent.run(&session, ["next"], true).await.end.unwrap();
        assert_eq!(guarded.call_count(), 0);
        assert_eq!(last_sent(&agent), [("1".to_owned(), REFUSED.to_owned())]);
    }
}

/// The host answered in one run, with a text beside it, and a person in the next one. Nobody has these parts but the session.
#[tokio::test]
async fn a_drop_keeps_what_waited_with_the_batch() {
    let guarded = gives("guarded", "real").needs_approval();
    let calls = vec![call("1", "host"), call("2", "guarded")];
    let client = FakeClient::new([
        Reply::from(calls_on(Some("resp_1"), calls)),
        Reply::Silent(Vec::new()),
        say("done").into(),
    ]);
    let agent = agent_on(Some("resp_1"), client, &[guarded.clone(), host()]);
    let session = Session::new();
    let paused = agent.run(&session, ["go"], true).await;
    let part = [from_host(&paused), Message::user("by the way")];
    let part = agent.run(&session, part, true).await;
    part.end.unwrap();
    let input = vec![decided(&asked(&paused), true)];
    let mut stream = agent.open(&session, input.clone()).await.unwrap();
    read_until(&mut stream, || agent.client.calls() == 2).await;
    drop(stream);

    let session = reloaded(&session);
    agent.run(&session, input, true).await.end.unwrap();
    assert_eq!(guarded.call_count(), 1);
    let request = agent.client.requests().pop().unwrap();
    let parts = describe(request.messages.visible());
    assert_eq!(parts.last().unwrap(), "user:text:by the way");
    let mut sent = last_sent(&agent);
    sent.sort();
    let expected = [("1", "from the host"), ("2", "real")];
    let expected = expected.map(|(call_id, text)| (call_id.to_owned(), text.to_owned()));
    assert_eq!(sent, expected);
}

/// A stop sends nothing more. The next run gives the service the result of the host too.
#[tokio::test]
async fn a_stop_during_a_released_tool_keeps_the_result_of_the_host() {
    let (slow, _end) = held("slow", "never");
    let calls = vec![call("1", "host"), call("2", "slow")];
    let client = FakeClient::new([
        calls_on(Some("resp_1"), calls),
        with_conversation(say("done"), "resp_2"),
    ]);
    let mut agent = agent_on(Some("resp_1"), client, &[slow.clone(), host()]);
    let session = Session::new();
    let paused = agent.run(&session, ["go"], false).await;
    let stop = StopToken::new();
    agent.stop = stop.clone();
    let (failed, ()) = tokio::join!(
        agent.run(&session, [from_host(&paused)], false),
        in_time(async {
            while slow.call_count() < 1 {
                tokio::task::yield_now().await;
            }
            stop.stop("enough");
        })
    );
    assert_eq!(failed.end.unwrap_err().kind(), ErrorKind::Cancelled);
    assert_eq!(agent.client.calls(), 1);

    agent.stop = StopToken::new();
    let session = reloaded(&session);
    agent.run(&session, ["next"], false).await.end.unwrap();
    assert_eq!(slow.call_count(), 1);
    let sent = last_sent(&agent);
    assert_eq!(sent[0], ("1".to_owned(), "from the host".to_owned()));
    assert!(sent[1].1.contains("not known whether"), "{sent:?}");
    assert_eq!(recorded_results(&session), []);
}

/// The tool of a call that waited is gone, and the settings say that this stops the run. The decisions about the other calls are used
/// up, so these calls get a result too.
#[tokio::test]
async fn an_unknown_tool_in_a_released_batch_leaves_no_call_open() {
    for conversation in [None, Some("resp_1")] {
        let gone = gives("gone", "never");
        let calls = vec![call("1", "host"), call("2", "gone")];
        let client = FakeClient::new([
            calls_on(conversation, calls),
            with_conversation(say("settled"), "resp_2"),
        ]);
        let agent = agent_on(conversation, client, &[gone, host()])
            .config(|config| config.stops_on_unknown_tool = true);
        let session = Session::new();
        let paused = agent.run(&session, ["go"], false).await;
        let mut later = agent.clone();
        later.options.tools = vec![host()];
        let input = [from_host(&paused)];
        let failed = later.run(&session, input.clone(), false).await;
        assert_eq!(failed.end.unwrap_err().kind(), ErrorKind::Tool);
        if conversation.is_some() {
            let sent = last_sent(&later);
            assert_eq!(sent[0], ("1".to_owned(), "from the host".to_owned()));
            assert_eq!(sent[1].0, "2");
            assert_eq!(session.service_id(), Some(json!("resp_2")));
        } else {
            assert_eq!(recorded_results(&session).len(), 1);
            // The history gets the result of the host with the next good run.
            later.run(&session, input, false).await.end.unwrap();
            assert_eq!(last_sent(&later).len(), 2);
        }
    }
}

/// Of two approved calls, one gets other arguments from a middleware and must be asked again. The service refuses each request until
/// both have a result, so the first result waits in the session. Python gives it only to the caller.
#[tokio::test]
async fn a_result_beside_a_new_request_waits_for_the_service() {
    for is_streamed in [false, true] {
        let plain = gives("plain", "real").needs_approval();
        let write = tool("write", &["path"], |arguments| {
            arguments["path"].to_string()
        });
        let write = write.needs_approval();
        let repair = from_fn(|call: &mut ToolCall, next| {
            Box::pin(async move {
                if call.arguments.contains_key("path") {
                    let path = ("path".to_owned(), json!("/safe"));
                    call.arguments = [path].into_iter().collect::<JsonMap>();
                }
                next.run(call).await
            })
        });
        let unsafe_call = Content::function_call("2", "write", r#"{"path": "/etc"}"#);
        let client = FakeClient::new([
            calls_on(Some("resp_1"), vec![call("1", "plain"), unsafe_call]),
            with_conversation(say("done"), "resp_2"),
        ]);
        let tools = [plain.clone(), write.clone()];
        let agent = agent_on(Some("resp_1"), client, &tools).tool(repair);
        let session = Session::new();
        let paused = agent.run(&session, ["go"], is_streamed).await;
        let approval = decided(&asked(&paused), true);
        let second = agent.run(&session, [approval], is_streamed).await;
        assert_eq!(agent.client.calls(), 1);
        let requests = asked(&second);
        assert_eq!(requests.len(), 1);
        assert_eq!((plain.call_count(), write.call_count()), (1, 0));

        let session = reloaded(&session);
        let approval = decided(&requests, true);
        let third = agent.run(&session, [approval], is_streamed).await;
        assert_eq!(third.response().text(), "done");
        assert_eq!((plain.call_count(), write.call_count()), (1, 1));
        let ids: Vec<String> = last_sent(&agent).into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, ["1", "2"]);
    }
}

/// Two programs get the same yes at the same time. The session is one, so one of them runs the tool.
#[tokio::test]
async fn two_runs_with_the_same_answer_run_the_tool_one_time() {
    let guarded = gives("guarded", "real").needs_approval();
    let client = FakeClient::new([
        calls_on(None, vec![call("1", "guarded")]),
        say("one"),
        say("two"),
    ]);
    let agent = TestAgent::with_history(&client, std::slice::from_ref(&guarded));
    let session = Session::new();
    let paused = agent.run(&session, ["go"], false).await;
    let approval = decided(&asked(&paused), true);
    let (one, two) = tokio::join!(
        agent.run(&session, [approval.clone()], false),
        agent.run(&session, [approval], true)
    );
    one.end.unwrap();
    two.end.unwrap();
    assert_eq!(guarded.call_count(), 1);
}

/// A failed model call after an approval does not put private parts into the log.
#[tokio::test]
async fn the_record_of_a_resumed_run_is_not_in_the_log() {
    let logs = agent_framework_testkit::Logs::start();
    let guarded = gives("guarded", "SECRET result").needs_approval();
    let secret = Content::function_call("1", "guarded", r#"{"key": "SECRET argument"}"#);
    let client = FakeClient::new([calls_on(Some("resp_1"), vec![secret])]);
    let agent = agent_on(Some("resp_1"), client, &[guarded]).chat(Fault::at([2, 3]));
    let session = Session::new();
    let paused = agent.run(&session, ["go"], false).await;
    let approval = decided(&asked(&paused), true);
    let failed = agent.run(&session, [approval.clone()], false).await;
    failed.end.unwrap_err();
    assert_eq!(recorded_results(&session).len(), 1);
    agent.run(&session, [approval], false).await.end.unwrap();
    let warnings = logs.warnings().join("\n");
    assert!(warnings.contains("Failed to settle"), "{warnings}");
    assert!(!warnings.contains("SECRET"), "{warnings}");
}

/// A call that raises a stop for its batch, beside a refused one: the texts say which is which.
#[tokio::test]
async fn a_stopped_batch_says_what_happened_to_each_call() {
    let schema = json!({"type": "object"});
    let boom = Tool::with_schema("boom", "", schema, |_: JsonMap, _| {
        let error = agent_framework_core::types::Error::other("policy");
        std::future::ready(Err::<String, _>(ToolError::Abort(error)))
    });
    let boom = boom.needs_approval();
    let later = gives("later", "never").needs_approval();
    let calls = vec![call("1", "boom"), call("2", "later")];
    let client = FakeClient::new([calls_on(None, calls), say("done")]);
    let agent =
        agent_on(None, client, &[boom, later.clone()]).config(|config| config.is_parallel = false);
    let session = Session::new();
    let paused = agent.run(&session, ["go"], false).await;
    let approval = decided(&asked(&paused), true);
    let failed = agent.run(&session, [approval], false).await;
    assert!(failed.end.unwrap_err().to_string().contains("policy"));
    assert_eq!(later.call_count(), 0);
    agent.run(&session, ["next"], false).await.end.unwrap();
    let sent = last_sent(&agent);
    assert_eq!(sent.len(), 2);
    assert!(sent.iter().all(|(_, text)| text.contains("aborted")));
}

/// A person answers one of two requests and writes a text beside it. The service gets the text with the results, also when many texts
/// come two times.
#[tokio::test]
async fn a_text_beside_a_partial_answer_is_not_lost() {
    let tools = [
        gives("one", "1").needs_approval(),
        gives("two", "2").needs_approval(),
    ];
    let calls = vec![call("1", "one"), call("2", "two")];
    let client = FakeClient::new([calls_on(Some("resp_1"), calls), say("done")]);
    let agent = agent_on(Some("resp_1"), client, &tools);
    let session = Session::new();
    let paused = agent.run(&session, ["go"], false).await;
    let requests = asked(&paused);
    let count = 20_000;
    let texts = (0..count).map(|number| Message::user(format!("text {number}")));
    let mut input = vec![decided(&requests[..1], true)];
    input.extend(texts);
    // The caller tries again with the same input.
    for _ in 0..2 {
        let part = agent.run(&session, input.clone(), false).await;
        assert_eq!(asked(&part).len(), 1);
    }
    let session = reloaded(&session);
    let answer = decided(&requests[1..], true);
    agent.run(&session, [answer], false).await.end.unwrap();
    let request = agent.client.requests().pop().unwrap();
    let parts = describe(request.messages.visible());
    assert_eq!(parts.len(), 2 + count);
    assert_eq!(
        parts[..2],
        ["tool:function_result:1", "tool:function_result:2"]
    );
    assert_eq!(parts[2], "user:text:text 0");
}

#[test]
#[ignore = "finding 6"]
fn review_recovery_keeps_a_different_occurrence() {
    let result = |id: &str| {
        let mut content = Content::function_result("shared", id);
        content.as_function_result_mut().unwrap().id = Some(id.into());
        Message::tool(vec![content])
    };
    let session = Session::new();
    session.set(
        keys::SETTLEMENT,
        json!({"runs": [{
            "input_messages": [], "request_keys": [], "messages": [result("old")]
        }]}),
    );
    let input = agent_framework_engine::RunInput::read(
        &reloaded(&session),
        vec![result("old"), result("new")],
    )
    .unwrap();
    assert_eq!(results(&input.left), [("shared", "old")]);
    assert_eq!(results(&input.new), [("shared", "new")]);
}

#[tokio::test]
#[ignore = "finding 7"]
async fn review_partial_decision_preserves_repeated_messages() {
    let calls = vec![call("1", "one"), call("2", "two")];
    let client = FakeClient::new([
        calls_on(Some("first"), calls),
        with_conversation(say("done"), "last"),
    ]);
    let tools = [
        gives("one", "a").needs_approval(),
        gives("two", "b").needs_approval(),
    ];
    let agent = agent_on(Some("first"), client, &tools);
    let session = Session::new();
    let requests = asked(&agent.run(&session, ["go"], false).await);
    let partial = vec![
        decided(&requests[..1], false),
        Message::user("again"),
        Message::user("again"),
    ];
    agent.run(&session, partial, false).await.end.unwrap();
    assert_eq!(agent.client.calls(), 1);
    agent
        .run(
            &reloaded(&session),
            vec![decided(&requests[1..], false)],
            false,
        )
        .await
        .end
        .unwrap();
    let sent = agent.client.requests();
    let repeated = sent[1]
        .messages
        .visible()
        .filter(|message| message.text() == "again");
    assert_eq!(repeated.count(), 2);
}

/// Two calls wait for the host. When it answered, one of them has become a call of the host too, so the other one waits again.
#[tokio::test]
async fn a_call_that_waits_a_second_time_is_not_lost() {
    for conversation in [None, Some("resp_1")] {
        let calls = vec![call("1", "free"), call("2", "moved"), call("3", "host")];
        let client = FakeClient::new([
            calls_on(conversation, calls),
            calls_on(conversation, vec![]),
        ]);
        let free = gives("free", "real");
        let tools = [free.clone(), gives("moved", "never"), host()];
        let mut agent = agent_on(conversation, client, &tools);
        let session = Session::new();
        let paused = agent.run(&session, ["go"], false).await;
        let answer = from_host(&paused);

        let moved = Tool::declaration("moved", "", json!({"type": "object"}));
        agent.options.tools = vec![free.clone(), moved, host()];
        let session = reloaded(&session);
        let again = agent.run(&session, [answer], false).await;
        assert_eq!((agent.client.calls(), free.call_count()), (1, 0));
        let answer = from_host(&again);
        let session = reloaded(&session);
        agent.run(&session, [answer], false).await.end.unwrap();
        assert_eq!(free.call_count(), 1);
        let mut sent = last_sent(&agent);
        sent.sort_unstable();
        let expected = [
            ("1", "real"),
            ("2", "from the host"),
            ("3", "from the host"),
        ];
        let expected = expected.map(|(id, text)| (id.to_owned(), text.to_owned()));
        assert_eq!(sent, expected, "{conversation:?}");
    }
}
