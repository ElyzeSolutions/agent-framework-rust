//! An answer as JSON.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{
    AgentResponse, ChatResponseUpdate, Content, ContinuationToken, FinishReason, UsageDetails,
};
use agent_framework_core::{
    AgentContext, AgentExt, ChatContext, ChatOptions, MiddlewareSet, ResponseFormat, from_fn,
};
use agent_framework_testkit::{FakeClient, Reply, in_time, say, update};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::support::map;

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

/// In Python, a client and an agent change the end of a stream with a method of a subclass. Here a middleware does it.
#[tokio::test]
async fn test_stream_finalization_preserves_client_and_agent_extension_points() {
    #[derive(Debug, PartialEq, Deserialize, schemars::JsonSchema)]
    struct Reply {
        reply: String,
    }
    for (of_client, of_agent) in [(false, false), (false, true), (true, false), (true, true)] {
        let calls: Arc<Mutex<Vec<&str>>> = Arc::default();
        let mut middleware = MiddlewareSet::new();
        if of_client {
            let calls = Arc::clone(&calls);
            middleware = middleware.with_chat(from_fn(move |context: &mut ChatContext, next| {
                let calls = Arc::clone(&calls);
                Box::pin(async move {
                    next.run(context).await?;
                    context.change_reply(|reply| {
                        reply.convert(
                            |update| update,
                            move |answer| {
                                calls.lock().unwrap().push("client");
                                answer
                            },
                        )
                    });
                    Ok(())
                })
            }));
        }
        if of_agent {
            let calls = Arc::clone(&calls);
            middleware = middleware.with_agent(from_fn(move |context: &mut AgentContext, next| {
                let calls = Arc::clone(&calls);
                Box::pin(async move {
                    next.run(context).await?;
                    context.change_reply(|reply| {
                        reply.convert(
                            |update| update,
                            move |answer| {
                                calls.lock().unwrap().push("agent");
                                answer
                            },
                        )
                    });
                    Ok(())
                })
            }));
        }
        let token = ContinuationToken(map(json!({"cursor": "next"})));
        let usage = |name, count| Content::usage(UsageDetails::from_iter([(name, count)]));
        let first = ChatResponseUpdate {
            message_id: Some("m1".to_owned()),
            ..update(vec![Content::text("First"), usage("input_token_count", 3)])
        };
        let second = ChatResponseUpdate {
            message_id: Some("m2".to_owned()),
            response_id: Some("response-2".to_owned()),
            finish_reason: Some(FinishReason::STOP),
            continuation_token: Some(token.clone()),
            additional_properties: Some(map(json!({"custom": "kept"}))),
            ..update(vec![
                Content::text(r#"{"reply":"Second"}"#),
                usage("output_token_count", 2),
            ])
        };
        let agent = ChatAgent::builder(FakeClient::new([vec![first, second]]));
        let agent = agent.name("example-agent").middleware(middleware);
        let agent = agent.build().unwrap();
        let options = ChatOptions {
            response_format: Some(ResponseFormat::of::<Reply>()),
            ..ChatOptions::default()
        };
        let mut stream = agent.run("Question").options(options).stream();
        let mut with_contents = 0;
        while let Some(update) = in_time(stream.next()).await {
            with_contents += usize::from(!update.unwrap().contents.is_empty());
        }
        let answer = in_time(stream.finish()).await.unwrap();
        let mut expected = Vec::new();
        expected.extend(of_client.then_some("client"));
        expected.extend(of_agent.then_some("agent"));
        assert_eq!(*calls.lock().unwrap(), expected);
        assert_eq!(with_contents, 2);
        let messages = answer.messages.iter();
        let messages = messages.map(|one| (one.message_id.as_deref(), one.text()));
        let expected = [
            (Some("m1"), "First".to_owned()),
            (Some("m2"), r#"{"reply":"Second"}"#.to_owned()),
        ];
        assert_eq!(messages.collect::<Vec<_>>(), expected);
        let authors = answer.messages.iter().map(|one| one.author_name.as_deref());
        assert_eq!(authors.collect::<Vec<_>>(), [Some("example-agent"); 2]);
        assert_eq!(answer.response_id.as_deref(), Some("response-2"));
        assert_eq!(answer.finish_reason, Some(FinishReason::STOP));
        assert_eq!(answer.continuation_token, Some(token));
        let usage = [("input_token_count", 3), ("output_token_count", 2)];
        assert_eq!(answer.usage_details, Some(UsageDetails::from_iter(usage)));
        assert_eq!(answer.additional_properties["custom"], "kept");
        let reply = "Second".to_owned();
        assert_eq!(answer.parse().unwrap(), Some(Reply { reply }));
    }
}
