//! The providers hear of a run that failed.

use super::*;
use crate::support::broken;

/// What two providers saw in a run whose model fails.
async fn seen_in_a_failure(is_streamed: bool) -> Vec<String> {
    let seen = Seen::default();
    let client = FakeClient::new([Reply::from(broken())]);
    let agent = ChatAgent::builder(client)
        .instructions("base instructions")
        .tools(named("base_function"))
        .provider(Probe::new("one", &seen, |turn| {
            turn.add_messages("one", [Message::system("context provider message")]);
        }))
        .provider(Probe::quiet("two", &seen))
        .build()
        .unwrap();
    let end = play(agent.run("user message"), is_streamed).await;
    assert_eq!(end.unwrap_err().message(), broken().message());
    seen.take()
}

const EXPECTED: [&str; 4] = [
    "one before user message",
    "two before user message",
    "two failed user message: The service is down.",
    "one failed user message: The service is down.",
];

#[tokio::test]
async fn run_async_invokes_ai_context_provider_when_get_response_fails_async() {
    let seen = seen_in_a_failure(false).await;
    let of_one = seen.iter().filter(|line| line.starts_with("one "));
    assert_eq!(of_one.collect::<Vec<_>>(), [EXPECTED[0], EXPECTED[3]]);
}

#[tokio::test]
async fn run_async_invokes_multiple_ai_context_providers_on_failure_async() {
    assert_eq!(seen_in_a_failure(false).await, EXPECTED);
}

#[tokio::test]
async fn run_streaming_async_invokes_ai_context_provider_when_get_response_fails_async() {
    assert_eq!(seen_in_a_failure(true).await, EXPECTED);
}
