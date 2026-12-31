//! The run that got the answer of a person fails at its model call, and the caller answers again.

use agent_framework_core::types::Content;
use agent_framework_core::{Session, Tool};
use agent_framework_testkit::{
    FakeClient, Fault, Requests, TestAgent, answer, contents, reloaded, results, saved_history,
    say, tool,
};

use super::{answers_to, approve};

/// The second model call fails.
fn agent(last: &str) -> (TestAgent, Tool) {
    let weather = tool("GetWeather", &[], |_| "Sunny, 22°C".to_owned()).needs_approval();
    let call = Content::function_call("call1", "GetWeather", "{}");
    let client = FakeClient::new([answer(vec![call]), say(last)]);
    let agent = TestAgent::with_history(&client, std::slice::from_ref(&weather));
    (agent.chat(Fault::at([2])), weather)
}

#[tokio::test]
async fn run_async_when_rejection_resume_fails_rejection_can_be_sent_again_async() {
    let (agent, weather) = agent("Understood, I will not check the weather.");
    let requests = Requests::new();
    let agent = agent.chat(requests.clone());
    let session = Session::new();
    let paused = agent.run(&session, ["What's the weather?"], false).await;
    let rejection = answers_to(&paused.response().messages, false);
    let failed = agent.run(&session, [rejection.clone()], false).await;
    failed.end.unwrap_err();

    let retry = agent.run(&session, [rejection], false).await;
    let text = retry.response().text();
    assert_eq!(text, "Understood, I will not check the weather.");
    assert_eq!(weather.call_count(), 0);
    let refused = "Error: Tool call invocation was rejected by user.";
    let sent = requests.last();
    assert_eq!(results(sent.messages.visible()), [("call1", refused)]);
}

#[tokio::test]
async fn run_async_when_approval_resume_fails_restored_session_can_send_approval_response_again_async()
 {
    let (agent, weather) = agent("The weather is sunny.");
    let session = Session::new();
    let paused = agent.run(&session, ["What's the weather?"], false).await;
    let copy = reloaded(&session);
    let failed = agent.run(&session, [approve(&paused)], false).await;
    failed.end.unwrap_err();
    assert_eq!(weather.call_count(), 1);

    // The older copy knows nothing of the first time. Its history still has the request.
    let approval = answers_to(&saved_history(&copy), true);
    let retry = agent.run(&copy, [approval], false).await;
    assert_eq!(retry.response().text(), "The weather is sunny.");
    assert_eq!(weather.call_count(), 2);
    let history = saved_history(&copy);
    let parts = contents(&history);
    let is_request = |content: &&Content| content.as_approval_request().is_some();
    assert!(parts.into_iter().any(|content| is_request(&content)));
    assert_eq!(results(&history), [("call1", "Sunny, 22°C")]);
}
