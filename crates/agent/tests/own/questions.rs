//! The reader goes away as soon as it sees the question to a person. The decision comes in the next run.

use std::future::ready;

use agent_framework_agent::{ChatAgent, SessionHistory, remove_finished_approvals};
use agent_framework_core::types::{
    ConsentRequest, Content, Error, ErrorKind, FunctionCall, JsonMap, Message, Role,
};
use agent_framework_core::{AgentExt, History, Session, Tool, ToolError};
use agent_framework_engine::SaveGate;
use agent_framework_testkit::{
    FakeClient, Reply, answer, broken_pair, describe, in_time, reloaded, results, saved_history,
    say, tool, update,
};
use futures_util::StreamExt;
use serde_json::json;

fn call(call_id: &str, name: &str) -> Content {
    FunctionCall::new(call_id, name, "{}").into()
}

fn delete() -> Tool {
    tool("delete", &[], |_| "deleted".to_owned()).needs_approval()
}

fn agent(client: &FakeClient, tools: &[Tool], saves_each_call: bool) -> ChatAgent {
    let agent = ChatAgent::builder(client.clone()).tools(tools.to_vec());
    let agent = agent.provider(History::new(SessionHistory::new()));
    agent.save_each_call(saves_each_call).build().unwrap()
}

/// Reads until the question, and leaves. Gives the question.
async fn leave_at_question(
    agent: &ChatAgent,
    session: &Session,
    gate: Option<SaveGate>,
) -> Content {
    let mut run = agent.run("delete it").session(session);
    if let Some(gate) = gate {
        run = run.value(gate);
    }
    let mut stream = run.stream();
    in_time(async {
        loop {
            let update = stream.next().await.unwrap().unwrap();
            let mut parts = update.contents.into_iter();
            if let Some(question) = parts.find(|part| part.user_input_request) {
                return question;
            }
        }
    })
    .await
}

fn yes(question: &Content) -> Message {
    Message::new(
        Role::USER,
        vec![question.to_approval_response(true).unwrap()],
    )
}

/// The history without the finished questions and decisions.
fn history(session: &Session) -> Vec<Message> {
    remove_finished_approvals(saved_history(session))
}

fn last(client: &FakeClient) -> Vec<Message> {
    let request = client.requests().pop().unwrap();
    request.messages.visible().cloned().collect()
}

#[tokio::test]
async fn the_conversation_is_whole_when_the_reader_leaves_at_the_question() {
    for each_call in [false, true] {
        let tool = delete();
        let parts = vec![Content::text("I must ask."), call("c1", "delete")];
        let first = Reply::Updates(vec![update(parts)]);
        let client = FakeClient::new([first, say("done").into(), say("fine").into()]);
        let agent = agent(&client, std::slice::from_ref(&tool), each_call);
        let session = Session::new();
        let question = leave_at_question(&agent, &session, None).await;
        let session = reloaded(&session);
        let done = in_time(agent.run(yes(&question)).session(&session)).await;
        assert_eq!(done.unwrap().text(), "done");
        assert_eq!(tool.call_count(), 1);
        let mut expected = vec![
            "user:text:delete it",
            "assistant:text:I must ask.",
            "assistant:function_call:c1",
            "tool:function_result:c1",
        ];
        assert_eq!(describe(&last(&client)), expected, "{each_call}");
        expected.push("assistant:text:done");
        assert_eq!(describe(&history(&session)), expected, "{each_call}");
        // No mark of a stopped run: the run was at its end.
        for message in saved_history(&session) {
            let mark = agent_framework_agent::STOPPED_ANSWER;
            assert!(!message.additional_properties.contains_key(mark));
        }

        let session = reloaded(&session);
        in_time(agent.run("thanks").session(&session))
            .await
            .unwrap();
        expected.push("user:text:thanks");
        assert_eq!(describe(&last(&client)), expected, "{each_call}");
    }
}

/// The person writes something else. The call stays open, and the model does not see it.
#[tokio::test]
async fn another_question_after_the_reader_left_works() {
    for each_call in [false, true] {
        let tool = delete();
        let client = FakeClient::new([answer(vec![call("c1", "delete")]), say("sunny")]);
        let agent = agent(&client, std::slice::from_ref(&tool), each_call);
        let session = Session::new();
        leave_at_question(&agent, &session, None).await;
        let session = reloaded(&session);
        in_time(agent.run("the weather?").session(&session))
            .await
            .unwrap();
        let expected = ["user:text:delete it", "user:text:the weather?"];
        assert_eq!(describe(&last(&client)), expected, "{each_call}");
        assert_eq!(tool.call_count(), 0);
    }
}

/// The answer behind a gate does not stay. Then the session still knows the call.
#[tokio::test]
async fn a_result_always_comes_with_its_call() {
    for each_call in [false, true] {
        let tool = delete();
        let host = Tool::declaration("show", "", json!({"type": "object"}));
        let batch = vec![call("c1", "delete"), call("c2", "show")];
        let client = FakeClient::new([answer(batch), say("done"), say("fine")]);
        let agent = agent(&client, &[tool.clone(), host], each_call);
        let session = Session::new();
        let gate = SaveGate::new();
        let held = gate.hold().unwrap();
        let question = leave_at_question(&agent, &session, Some(gate)).await;
        drop(held);
        let session = reloaded(&session);
        let shown = Message::tool(vec![Content::function_result("c2", "shown")]);
        let run = agent.run(vec![yes(&question), shown]).session(&session);
        assert_eq!(in_time(run).await.unwrap().text(), "done");
        assert_eq!(tool.call_count(), 1);
        let expected = [("c1", "deleted"), ("c2", "shown")];
        assert_eq!(results(&last(&client)), expected);

        let session = reloaded(&session);
        in_time(agent.run("thanks").session(&session))
            .await
            .unwrap();
        assert_eq!(broken_pair(&last(&client)), None, "{each_call}");
        assert_eq!(broken_pair(&history(&session)), None, "{each_call}");
        let texts = describe(&history(&session));
        let first = texts.iter().filter(|part| *part == "user:text:delete it");
        assert_eq!(first.count(), 1, "{each_call} {texts:?}");
        assert_eq!(client.calls(), 3);
    }
}

/// One tool is finished when the other one asks. Its result is there one time.
#[tokio::test]
async fn a_finished_result_beside_the_question_is_there_once() {
    for each_call in [false, true] {
        let look = tool("look", &[], |_| "seen".to_owned());
        let schema = json!({"type": "object"});
        let connect = Tool::with_schema("connect", "", schema, |_: JsonMap, _| {
            let consent = Content::from(ConsentRequest {
                id: None,
                consent_link: "https://example.com/consent".to_owned(),
            });
            ready(Err::<String, _>(ToolError::NeedsInput(vec![consent])))
        });
        let batch = vec![call("c0", "look"), call("c1", "connect")];
        let client = FakeClient::new([answer(batch), say("done"), say("fine")]);
        let agent = agent(&client, &[look.clone(), connect], each_call);
        let session = Session::new();
        leave_at_question(&agent, &session, None).await;
        for input in ["I allowed it", "thanks"] {
            let session = &session;
            in_time(agent.run(input).session(session)).await.unwrap();
            let last = last(&client);
            assert_eq!(broken_pair(&last), None, "{each_call}");
            assert_eq!(results(&last)[0], ("c0", "seen"));
            let texts = describe(&last).into_iter();
            let first = texts.filter(|part| part == "user:text:delete it");
            assert_eq!(first.count(), 1, "{each_call}");
        }
        assert_eq!(look.call_count(), 1);
    }
}

/// A host sends its result again, for example after a broken connection.
#[tokio::test]
async fn a_result_that_comes_two_times_goes_to_the_model_once() {
    for each_call in [false, true] {
        let host = Tool::declaration("show", "", json!({"type": "object"}));
        let replies = [
            answer(vec![call("c1", "show")]),
            say("one"),
            say("two"),
            // A provider can use an id again.
            answer(vec![call("c1", "show")]),
            say("three"),
        ];
        let client = FakeClient::new(replies);
        let agent = agent(&client, &[host], each_call);
        let session = Session::new();
        let shown = |text: &str| Message::tool(vec![Content::function_result("c1", text)]);
        let inputs: [Message; 5] = [
            "show it".into(),
            shown("shown"),
            shown("shown"),
            "again".into(),
            shown("other"),
        ];
        for input in inputs {
            let _ = in_time(agent.run(input).session(&session)).await.unwrap();
        }
        let seen = client.requests().into_iter().map(|request| {
            let messages: Vec<Message> = request.messages.visible().cloned().collect();
            let results = results(&messages).into_iter();
            results.map(|(_, text)| text.to_owned()).collect::<Vec<_>>()
        });
        let seen: Vec<_> = seen.collect();
        assert_eq!(seen[2], ["shown"], "{each_call}");
        assert_eq!(seen[4], ["shown", "other"], "{each_call}");
    }
}

/// The model fails after the approved tool ran. The next run still has the call, the result and the question in the right order.
#[tokio::test]
async fn a_failed_run_after_the_decision_keeps_the_call_before_its_result() {
    for each_call in [false, true] {
        let tool = delete();
        let failure = Error::new(ErrorKind::ChatClient, "The service is down.");
        let replies = [
            Reply::from(answer(vec![call("c1", "delete")])),
            Reply::from(failure),
            Reply::from(say("done")),
        ];
        let client = FakeClient::new(replies);
        let agent = agent(&client, std::slice::from_ref(&tool), each_call);
        let session = Session::new();
        let gate = SaveGate::new();
        let held = gate.hold().unwrap();
        let question = leave_at_question(&agent, &session, Some(gate)).await;
        drop(held);
        let run = agent.run(yes(&question)).session(&session);
        in_time(run).await.unwrap_err();
        let session = reloaded(&session);
        let done = in_time(agent.run("and now?").session(&session)).await;
        assert_eq!(done.unwrap().text(), "done");
        assert_eq!(tool.call_count(), 1);
        let expected = [
            "user:text:delete it",
            "assistant:function_call:c1",
            "tool:function_result:c1",
            "user:text:and now?",
        ];
        assert_eq!(describe(&last(&client)), expected, "{each_call}");
        assert_eq!(broken_pair(&history(&session)), None, "{each_call}");
    }
}

/// A person and the host answer in one message each. All of it is there one time, also after one more start.
#[tokio::test]
async fn the_answers_of_a_person_and_of_the_host_are_saved_once() {
    for each_call in [false, true] {
        let (tool, look) = (delete(), tool("look", &[], |_| "seen".to_owned()));
        let host = Tool::declaration("show", "", json!({"type": "object"}));
        let batch = vec![call("c1", "delete"), call("c2", "show"), call("c3", "look")];
        let client = FakeClient::new([answer(batch), say("done"), say("fine")]);
        let agent = agent(&client, &[tool, host, look], each_call);
        let session = Session::new();
        let paused = in_time(agent.run("go").session(&session)).await.unwrap();
        let question = paused.user_input_requests();
        let question = question.filter(|part| part.as_approval_request().is_some());
        let question = question.last().unwrap();
        let shown = Message::tool(vec![Content::function_result("c2", "shown")]);
        let session = reloaded(&session);
        let run = agent.run(vec![yes(question), shown]).session(&session);
        in_time(run).await.unwrap();
        let session = reloaded(&session);
        in_time(agent.run("thanks").session(&session))
            .await
            .unwrap();
        let saved = history(&session);
        assert_eq!(broken_pair(&saved), None, "{each_call}");
        let mut ids: Vec<_> = results(&saved).into_iter().map(|(id, _)| id).collect();
        ids.sort_unstable();
        assert_eq!(ids, ["c1", "c2", "c3"], "{each_call}");
        let last = last(&client);
        assert_eq!(broken_pair(&last), None, "{each_call}");
        assert_eq!(results(&last).len(), 3, "{each_call}");
    }
}
