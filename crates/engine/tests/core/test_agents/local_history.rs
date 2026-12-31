//! The program keeps the history and saves it after each model call.

use std::sync::Arc;

use agent_framework_core::types::Message;
use agent_framework_core::{History, Session, Tool, Turn};
use agent_framework_testkit::{
    FakeClient, Fault, Inbox, Reply, TestAgent, answer, describe, results, say, tool,
};

use super::{
    ANSWER, Prepare, QUESTION, Spy, lookup_weather, spied, storing, weather, weather_agent,
};
use crate::test_function_invocation_recovery::{NOTHING, assert_failed, call};

fn with_ids(answers: [agent_framework_core::types::ChatResponse; 2]) -> [Reply; 2] {
    let mut place = 0;
    answers.map(|mut answer| {
        place += 1;
        answer.response_id = Some(format!("resp_call_{place}"));
        answer.into()
    })
}

async fn assert_saves_each_call(is_streamed: bool) {
    let spy = Spy::with([
        Message::user("Earlier question"),
        Message::assistant("Earlier answer"),
    ]);
    let client = FakeClient::new(with_ids(weather()));
    let agent = weather_agent(&client, History::new(spy.clone()));
    let session = Session::new();
    let played = agent.run(&session, [QUESTION], is_streamed).await;
    assert_eq!(played.response().text(), ANSWER);
    assert_eq!(played.response().response_id, None);
    assert_eq!(client.calls(), 2);
    let expected = [
        "user:text:Earlier question",
        "assistant:text:Earlier answer",
        "user:text:What's the weather in Seattle?",
        "assistant:function_call:call_1",
        "tool:function_result:call_1",
        "assistant:text:It is sunny in Seattle.",
    ];
    let log = spy.log();
    assert_eq!((log.loads, log.saves), (2, 2));
    assert_eq!(describe(&log.messages), expected);
    let last = &client.requests()[1];
    assert_eq!(describe(last.messages.visible()), expected[..5]);
    assert_eq!(session.service_id(), None);
}

#[tokio::test]
async fn test_chat_agent_persists_history_per_service_call() {
    assert_saves_each_call(false).await;
}

#[tokio::test]
async fn test_chat_agent_persists_history_per_service_call_streaming() {
    assert_saves_each_call(true).await;
}

/// Python tests it with a history in a vector store. The rule is about each provider that adds a tool and an instruction.
#[tokio::test]
async fn test_vector_history_search_tool_is_available_with_per_service_call_persistence() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([answer(vec![call("1", "search_history")]), say("done")]);
        let agent = TestAgent::new(&client, &[])
            .provider(History::new(Spy::default()))
            .provider(Prepare(|turn: &mut Turn| {
                turn.add_tool(tool("search_history", &[], |_| "nothing".to_owned()));
                turn.add_instructions("Use search_history");
            }))
            .each_call();
        let played = agent.run(&Session::new(), ["question"], is_streamed).await;
        assert_eq!(played.response().text(), "done");
        let requests = client.requests();
        assert_eq!(requests.len(), 2);
        for request in requests {
            let names: Vec<_> = request.options.tools.iter().map(Tool::name).collect();
            assert_eq!(names, ["search_history"]);
            let instructions = request.options.instructions;
            assert_eq!(instructions, Some("Use search_history".into()));
        }
    }
}

#[tokio::test]
async fn test_message_injection_persists_each_injected_service_call() {
    for is_streamed in [false, true] {
        let spy = Spy::default();
        let inbox = Inbox::new();
        let late = inbox.clone();
        let first = Reply::decide(move |_| {
            late.put("m1", Message::user("queued during first service call"));
            say("first")
        });
        let client = FakeClient::new([first, say("second").into()]);
        let mut agent = TestAgent::new(&client, &[])
            .provider(History::new(spy.clone()))
            .each_call();
        agent.late_messages = Some(Arc::new(inbox));
        let played = agent
            .run(&Session::new(), ["initial message"], is_streamed)
            .await;
        assert_eq!(played.response().messages.last().unwrap().text(), "second");
        let requests = client.requests();
        let seen = requests[1].messages.visible().map(Message::text);
        let expected = [
            "initial message",
            "first",
            "queued during first service call",
        ];
        assert_eq!(seen.collect::<Vec<_>>(), expected);
        assert_eq!(requests[0].messages.visible().count(), 1);
        assert_eq!(spy.counts(), (2, 2));
        assert_eq!(spy.texts()[..3], expected);
        assert_eq!(spy.texts()[3..], ["second"]);
    }
}

#[tokio::test]
async fn test_psc_flag_on_store_false_persists_after_each_service_call() {
    for is_streamed in [false, true] {
        let spy = Spy::default();
        let client = spied(&spy, weather());
        let agent = weather_agent(&client, History::new(spy.clone()));
        let session = Session::new();
        let played = agent.run(&session, [QUESTION], is_streamed).await;
        assert_eq!(played.response().text(), ANSWER);
        assert_eq!(client.calls(), 2);
        assert_eq!(spy.log().saves_before_call, [0, 1]);
        assert_eq!(spy.counts(), (2, 2));
        assert_eq!(session.service_id(), None);
    }
}

#[tokio::test]
async fn test_psc_flag_on_store_false_override_behaves_as_mode_a() {
    for is_streamed in [false, true] {
        let spy = Spy::default();
        let client = storing(spied(&spy, weather()));
        let mut agent = weather_agent(&client, History::new(spy.clone()));
        agent.options.store = Some(false);
        let session = Session::new();
        let played = agent.run(&session, [QUESTION], is_streamed).await;
        assert!(played.end.is_ok());
        assert_eq!(spy.log().saves_before_call, [0, 1]);
        assert_eq!(spy.counts(), (2, 2));
        assert_eq!(session.service_id(), None);
    }
}

#[tokio::test]
async fn test_psc_flag_on_respects_store_outputs_flag() {
    for is_streamed in [false, true] {
        let spy = Spy::default();
        let client = storing(FakeClient::new(super::stored(weather())));
        let mut history = History::new(spy.clone());
        history.save_answers = false;
        let agent = weather_agent(&client, history);
        let played = agent.run(&Session::new(), [QUESTION], is_streamed).await;
        assert!(played.end.is_ok());
        let log = spy.log();
        assert_eq!(log.saves, 2);
        let expected = [
            "user:text:What's the weather in Seattle?",
            "tool:function_result:call_1",
        ];
        assert_eq!(describe(&log.messages), expected);
    }
}

#[tokio::test]
async fn test_psc_retry_does_not_duplicate_history_saved_before_failure() {
    for is_streamed in [false, true] {
        let spy = Spy::default();
        let client = FakeClient::new(weather());
        let agent = weather_agent(&client, History::new(spy.clone())).chat(Fault::at([2]));
        let session = Session::new();
        let failed = agent.run(&session, [QUESTION], is_streamed).await;
        assert_failed(&failed, "model down");
        let expected = [
            "user:text:What's the weather in Seattle?",
            "assistant:function_call:call_1",
            "tool:function_result:call_1",
        ];
        assert_eq!(describe(&spy.log().messages), expected[..2]);

        let retry = agent.run(&session, NOTHING, is_streamed).await;
        assert_eq!(retry.response().text(), ANSWER);
        let requests = client.requests();
        let last = &requests.last().unwrap().messages;
        assert_eq!(describe(last.visible()), expected);
        let text = "Weather in Seattle: sunny";
        assert_eq!(results(last.visible()), [("call_1", text)]);
    }
}

#[tokio::test]
async fn test_psc_flag_off_store_false_persists_once_at_end() {
    for is_streamed in [false, true] {
        let spy = Spy::default();
        let client = spied(&spy, weather());
        let agent =
            TestAgent::new(&client, &[lookup_weather()]).provider(History::new(spy.clone()));
        let played = agent.run(&Session::new(), [QUESTION], is_streamed).await;
        assert_eq!(played.response().text(), ANSWER);
        assert_eq!(client.calls(), 2);
        assert_eq!(spy.log().saves_before_call, [0, 0]);
        assert_eq!(spy.log().saves, 1);
    }
}
