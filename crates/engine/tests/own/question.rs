//! A tool asks the caller a question. The answer must find the call, also in another process.

use agent_framework_core::types::{ConsentRequest, Content, JsonMap, Message, Role};
use agent_framework_core::{Session, Tool, ToolError};
use agent_framework_engine::answer_to;
use agent_framework_testkit::{FakeAgent, FakeClient, answer, restored, results, say};
use serde_json::json;

use super::{call, gives, with_conversation};

/// A tool that asks for a number.
fn asks() -> Tool {
    let schema = json!({"type": "object"});
    Tool::with_schema("ask", "", schema, |_: JsonMap, _| {
        let mut question = Content::text("Which number?");
        question.user_input_request = true;
        std::future::ready(Err::<String, _>(ToolError::NeedsInput(vec![question])))
    })
}

#[tokio::test]
async fn an_answer_to_a_question_releases_the_guarded_call_beside_it() {
    for is_streamed in [false, true] {
        let guarded = gives("guarded", "guarded result").needs_approval();
        let client = FakeClient::new([
            answer(vec![call("c1", "ask")]),
            answer(vec![call("c2", "guarded"), call("c3", "host")]),
            say("done"),
        ]);
        let host = Tool::declaration("host", "", json!({"type": "object"}));
        let agent = FakeAgent::new(&client, &[asks(), guarded.clone(), host]);
        let session = Session::new();
        let first = agent.play("go", &session, is_streamed).await;
        let questions = first.requests();
        assert_eq!(questions.len(), 1);
        let json = questions[0].to_json();
        assert_eq!(json["call_id"], "c1");
        assert!(json["id"].is_string());

        // The question and its answer live through JSON.
        let question: Content = serde_json::from_str(&json!(questions[0]).to_string()).unwrap();
        let reply = answer_to(&question, "7").unwrap();
        let input = Message::new(Role::USER, vec![reply]);
        let second = agent
            .play(vec![input], &restored(&session), is_streamed)
            .await;
        assert_eq!(client.calls(), 2);
        assert_eq!(second.requests().len(), 2);
        assert_eq!(guarded.call_count(), 0);
    }
}

#[tokio::test]
async fn a_question_beside_a_call_of_the_host_waits_for_both_answers() {
    let calls = vec![call("c1", "guarded"), call("c2", "host")];
    let client = FakeClient::new([answer(calls), say("done")]);
    let host = Tool::declaration("host", "", json!({"type": "object"}));
    let asks_later = asks();
    let guarded = Tool::with_schema("guarded", "", json!({"type": "object"}), |_: JsonMap, _| {
        std::future::ready("guarded result")
    });
    let guarded = guarded.needs_approval();
    let agent = FakeAgent::new(&client, &[guarded.clone(), host, asks_later]);
    let session = Session::new();
    let first = agent.play("go", &session, false).await;
    let requests = first.requests();
    let host = requests.iter().find_map(|request| {
        request.as_function_call()?;
        answer_to(request, "host result")
    });
    let input = Message::new(Role::USER, vec![host.unwrap()]);
    let second = agent.play(vec![input], &session, false).await;
    assert_eq!(second.response().messages.len(), 0);

    let session = restored(&session);
    let approval = requests
        .iter()
        .find_map(|request| request.to_approval_response(true).ok());
    let input = Message::new(Role::USER, vec![approval.unwrap()]);
    let last = agent.play(vec![input], &session, false).await;
    assert_eq!(last.response().text(), "done");
    let expected = [("c1", "guarded result")];
    assert_eq!(results(&last.response().messages), expected);
    assert_eq!(guarded.call_count(), 1);
}

/// A caller that knows only the id of the call gives one result for the call, whatever the tool asked.
#[tokio::test]
async fn one_answer_is_enough_for_two_questions_of_a_call() {
    let ask = Tool::with_schema("ask", "", json!({"type": "object"}), |_: JsonMap, _| {
        let questions = ["Which number?", "Say it as a result."].map(|text| {
            let mut question = Content::text(text);
            question.user_input_request = true;
            question
        });
        std::future::ready(Err::<String, _>(ToolError::NeedsInput(questions.into())))
    });
    for is_streamed in [false, true] {
        let calls = answer(vec![call("c1", "ready"), call("c2", "ask")]);
        let client = FakeClient::new([
            with_conversation(calls, "resp_1"),
            with_conversation(say("done"), "resp_2"),
        ]);
        let agent = FakeAgent::new(&client, &[gives("ready", "here"), ask.clone()]);
        let session = Session::new();
        let first = agent.play("go", &session, is_streamed).await;
        assert_eq!(first.requests().len(), 2);
        let input = Message::new(Role::TOOL, vec![Content::function_result("c2", "7")]);
        let session = restored(&session);
        let last = agent.play(vec![input], &session, is_streamed).await;
        assert_eq!(last.response().text(), "done");
        let requests = client.requests();
        let sent = requests[1].messages.visible().cloned();
        let sent: Vec<Message> = sent.collect();
        assert_eq!(results(&sent), [("c1", "here"), ("c2", "7")]);
    }
}

#[test]
fn a_part_that_names_no_call_has_no_answer() {
    assert_eq!(answer_to(&Content::text("no question"), "7"), None);
}

/// Without the ids, the program does not know which call needs the consent.
#[tokio::test]
async fn a_request_for_a_consent_has_the_ids_of_its_call() {
    for own in [None, Some(""), Some("oa1")] {
        let schema = json!({"type": "object"});
        let mail = Tool::with_schema("mail", "", schema, move |_: JsonMap, _| {
            let consent = ConsentRequest {
                id: own.map(str::to_owned),
                consent_link: "https://consent.example.com".to_owned(),
            };
            std::future::ready(Err::<String, _>(ToolError::NeedsInput(vec![
                consent.into(),
            ])))
        });
        let mut call = call("c1", "mail");
        call.as_function_call_mut().unwrap().id = Some("occurrence".to_owned());
        let client = FakeClient::new([answer(vec![call])]);
        let agent = FakeAgent::new(&client, &[mail]);
        let session = Session::new();
        let played = agent.play("go", &session, false).await;
        let requests = played.requests();
        let json = requests[0].to_json();
        let id = own.filter(|id| !id.is_empty()).unwrap_or("occurrence");
        assert_eq!((&json["id"], &json["call_id"]), (&json!(id), &json!("c1")));
        // The call has its result, so nobody waits for an answer.
        assert!(answer_to(&requests[0], "yes").is_none());
        assert_eq!(results(&played.response().messages).len(), 1);
    }
}
