//! What stays in the history when a person decides about a call.

use agent_framework_agent::{ChatAgent, SessionHistory};
use agent_framework_core::types::{AgentResponse, ChatResponse, Content};
use agent_framework_core::{AgentExt as _, History, Session, Tool};
use agent_framework_testkit::{
    FakeClient, answer, describe, kinds, results, saved_history, say, tool,
};

use crate::support::{decide, keeps_conversations, last, play, questions};

const DONE: &str = "The weather in Amsterdam is sunny and 22°C.";

struct Talk {
    client: FakeClient,
    weather: Tool,
    session: Session,
    answer: AgentResponse,
}

/// Asks for the weather, and answers the question about the call.
async fn talk(
    client: FakeClient,
    saves_each_call: bool,
    has_history: bool,
    approved: bool,
) -> Talk {
    let weather = tool("GetWeather", &["city"], |_| "Sunny, 22°C".to_owned()).needs_approval();
    let mut agent = ChatAgent::builder(client.clone()).tools(weather.clone());
    if has_history {
        agent = agent.provider(History::new(SessionHistory::new()));
    }
    let agent = agent.save_each_call(saves_each_call).build().unwrap();
    let session = Session::new();
    let asked = agent.run("What's the weather?").session(&session);
    let asked = play(asked, false).await.unwrap();
    assert_eq!(questions(&asked).len(), 1);
    assert_eq!((client.calls(), weather.call_count()), (1, 0));
    let answer = agent.run(decide(&asked, approved)).session(&session);
    let answer = play(answer, false).await.unwrap();
    assert_eq!(client.calls(), 2);
    Talk {
        client,
        weather,
        session,
        answer,
    }
}

fn model(last: &str) -> [ChatResponse; 2] {
    let call = Content::function_call("call1", "GetWeather", r#"{"city": "Amsterdam"}"#);
    [answer(vec![call]), say(last)]
}

/// The history without the question for the person and the decision.
fn plain_history(session: &Session) -> Vec<String> {
    let parts = describe(&saved_history(session));
    let is_plain = |part: &String| !part.contains(":function_approval_");
    parts.into_iter().filter(is_plain).collect()
}

async fn persists_correct_history(saves_each_call: bool) {
    let talk = talk(FakeClient::new(model(DONE)), saves_each_call, true, true).await;
    assert_eq!(talk.weather.call_count(), 1);
    let expected = [
        "user:text:What's the weather?".to_owned(),
        "assistant:function_call:call1".to_owned(),
        "tool:function_result:call1".to_owned(),
        format!("assistant:text:{DONE}"),
    ];
    assert_eq!(plain_history(&talk.session), expected);
    let request = last(&talk.client);
    assert_eq!(describe(request.messages.visible()), expected[..3]);
}

#[tokio::test]
async fn run_async_approval_required_per_service_call_persistence_persists_correct_history_async() {
    persists_correct_history(true).await;
}

#[tokio::test]
async fn run_async_approval_required_end_of_run_persistence_persists_correct_history_async() {
    persists_correct_history(false).await;
}

#[tokio::test]
async fn run_async_approval_required_service_stored_history_completes_without_error_async() {
    let replies = model(DONE).map(|reply| ChatResponse {
        conversation_id: Some("thread-456".into()),
        ..reply
    });
    let client = keeps_conversations(FakeClient::new(replies));
    let talk = talk(client, false, false, true).await;
    assert_eq!(talk.weather.call_count(), 1);
    assert_eq!(talk.session.service_id(), Some("thread-456".into()));
    assert_eq!(talk.answer.text(), DONE);
    let request = last(&talk.client);
    let conversation = request.options.conversation_id.as_deref();
    assert_eq!(conversation, Some("thread-456"));
    // The service has the call already.
    assert_eq!(kinds(request.messages.visible()), ["function_result"]);
}

#[tokio::test]
async fn run_async_approval_rejected_persists_rejection_in_history_async() {
    let sorry = "I'm sorry, I cannot check the weather without your approval.";
    let talk = talk(FakeClient::new(model(sorry)), true, true, false).await;
    assert_eq!(talk.weather.call_count(), 0);
    let history = saved_history(&talk.session);
    let request = last(&talk.client);
    let sent: Vec<_> = request.messages.visible().cloned().collect();
    for messages in [&history, &sent] {
        let results = results(messages);
        assert_eq!(results.len(), 1);
        assert!(results[0].1.contains("rejected"), "{results:?}");
    }
    let history = plain_history(&talk.session);
    assert_eq!(history[0], "user:text:What's the weather?");
    assert_eq!(*history.last().unwrap(), format!("assistant:text:{sorry}"));
}
