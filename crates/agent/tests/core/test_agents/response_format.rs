//! An answer as JSON.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{AgentResponse, Content};
use agent_framework_core::{AgentExt, ChatOptions, ResponseFormat};
use agent_framework_testkit::{FakeClient, Reply, in_time, say, update};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, PartialEq, Deserialize, schemars::JsonSchema)]
struct Greeting {
    greeting: String,
}

/// Runs with the format in the options of the agent or of the run, and checks that the model got it.
async fn run(
    format: ResponseFormat,
    of_agent: bool,
    is_streamed: bool,
    text: &str,
) -> AgentResponse {
    let reply = if is_streamed {
        Reply::from(vec![update(vec![Content::text(text)])])
    } else {
        Reply::from(say(text))
    };
    let client = FakeClient::new([reply]);
    let options = ChatOptions {
        response_format: Some(format.clone()),
        ..ChatOptions::default()
    };
    let mut agent = ChatAgent::builder(client.clone());
    if of_agent {
        agent = agent.options(&options);
    }
    let agent = agent.build().unwrap();
    let mut run = agent.run("Hello");
    if !of_agent {
        run = run.options(options);
    }
    let answer = if is_streamed {
        in_time(run.stream().finish()).await
    } else {
        in_time(run).await
    };
    assert_eq!(client.requests()[0].options.response_format, Some(format));
    let answer = answer.unwrap();
    assert_eq!(answer.text(), text);
    answer
}

fn any_object() -> ResponseFormat {
    let schema = json!({"type": "object", "properties": {"greeting": {"type": "string"}}});
    ResponseFormat::schema("greeting", schema)
}

fn greeting(text: &str) -> Greeting {
    let greeting = text.to_owned();
    Greeting { greeting }
}

#[tokio::test]
async fn test_chat_client_agent_streaming_response_format_from_default_options() {
    let format = ResponseFormat::of::<Greeting>();
    let answer = run(format, true, true, r#"{"greeting": "Hello"}"#).await;
    assert_eq!(answer.parse().unwrap(), Some(greeting("Hello")));
}

#[tokio::test]
async fn test_chat_client_agent_streaming_response_format_from_run_options() {
    let format = ResponseFormat::of::<Greeting>();
    let answer = run(format, false, true, r#"{"greeting": "Hi"}"#).await;
    assert_eq!(answer.parse().unwrap(), Some(greeting("Hi")));
}

#[tokio::test]
async fn test_chat_client_agent_response_format_dict_from_default_options() {
    let answer = run(any_object(), true, false, r#"{"greeting": "Hello"}"#).await;
    let value: Option<Value> = answer.parse().unwrap();
    assert_eq!(value, Some(json!({"greeting": "Hello"})));
}

#[tokio::test]
async fn test_chat_client_agent_streaming_response_format_dict_from_run_options() {
    let answer = run(any_object(), false, true, r#"{"greeting": "Hi"}"#).await;
    let value: Option<Value> = answer.parse().unwrap();
    assert_eq!(value, Some(json!({"greeting": "Hi"})));
}
