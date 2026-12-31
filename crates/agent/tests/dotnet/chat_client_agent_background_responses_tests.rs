use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{ContinuationToken, JsonMap, Message};
use agent_framework_core::{AgentExt as _, ChatOptions};
use agent_framework_testkit::{FakeClient, say};
use serde_json::json;

use crate::support::{keeps_conversations, last, play, session_of};

/// Asks for an answer in the background, once new and once with a token.
async fn run_in_background(is_streamed: bool) {
    let token = ContinuationToken(JsonMap::from_iter([("id".to_owned(), json!("resp_1"))]));
    for token in [None, Some(token)] {
        let client = keeps_conversations(FakeClient::new([say("response")]));
        let agent = ChatAgent::builder(client.clone()).build().unwrap();
        let options = ChatOptions {
            continuation_token: token.clone(),
            extra: JsonMap::from_iter([("background".to_owned(), true.into())]),
            ..ChatOptions::default()
        };
        let input = match token {
            Some(_) => Vec::new(),
            None => vec![Message::user("Hi")],
        };
        let session = session_of("conversation-id");
        let run = agent.run(input).session(&session).options(options);
        play(run, is_streamed).await.unwrap();
        let options = last(&client).options;
        assert_eq!(options.extra["background"], true);
        assert_eq!(options.continuation_token, token);
    }
}

#[tokio::test]
async fn run_async_propagates_background_responses_properties_to_chat_client_async() {
    run_in_background(false).await;
}

#[tokio::test]
async fn run_streaming_async_propagates_background_responses_properties_to_chat_client_async() {
    run_in_background(true).await;
}
