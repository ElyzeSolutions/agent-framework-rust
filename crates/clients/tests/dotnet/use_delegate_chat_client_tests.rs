use agent_framework_clients::ChatLayers as _;
use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, Content};
use agent_framework_core::{ChatClient as _, ChatOptions, ChatStream, Delivery};
use agent_framework_testkit::{FakeClient, in_time, say};

use crate::support::{WAYS, part, read, request};

/// A value that the function gives to the inner client, as the `AsyncLocal` of the test in .NET.
#[derive(Clone, PartialEq, Debug)]
struct Local(u32);

fn with_text(mut response: ChatResponse, more: &str) -> ChatResponse {
    let content = response.messages[0].contents.last_mut().unwrap();
    let text = format!("{}{more}", content.as_text().unwrap());
    *content = Content::text(text);
    response
}

#[tokio::test]
async fn get_response_func_context_propagated() {
    for delivery in WAYS {
        let inner = FakeClient::new([say("hello")]);
        let client = inner.clone().layers().wrap_fn(|mut request, next| {
            assert!(request.call.values.get::<Local>().is_none());
            request.call.values.typed_mut().insert(Local(42));
            // The answer is changed as a whole, so a reader gets no update before it.
            request.delivery = Delivery::Whole;
            let answer = next.respond(request);
            ChatStream::generate(|_| async move {
                let response = answer.finish().await?;
                Ok(with_text(response, " world"))
            })
        });
        let request = request("hi", ChatOptions::default(), delivery);
        let response = in_time(client.build().respond(request.clone()).finish()).await;
        assert_eq!(response.unwrap().text(), "hello world");
        assert!(request.call.values.get::<Local>().is_none());
        let seen = inner.requests().remove(0);
        assert_eq!(seen.call.values.get::<Local>(), Some(&Local(42)));
    }
}

#[tokio::test]
async fn get_streaming_response_func_context_propagated() {
    for delivery in WAYS {
        let inner = FakeClient::new([say("hello")]);
        let client = inner.clone().layers().wrap_fn(|mut request, next| {
            request.call.values.typed_mut().insert(Local(42));
            let is_streamed = request.delivery == Delivery::Streamed;
            let mut answer = next.respond(request);
            ChatStream::generate(move |out| async move {
                use futures_util::StreamExt as _;
                while let Some(update) = answer.next().await {
                    out.send(update?).await;
                }
                if is_streamed {
                    out.send(part(" world")).await;
                }
                Ok(with_text(answer.finish().await?, " world"))
            })
        });
        let request = request("hi", ChatOptions::default(), delivery);
        let (updates, response) = read(client.build().respond(request)).await;
        assert_eq!(response.unwrap().text(), "hello world");
        let texts: Vec<_> = updates.iter().map(ChatResponseUpdate::text).collect();
        match delivery {
            Delivery::Streamed => assert_eq!(texts, ["hello", " world"]),
            Delivery::Whole => assert_eq!(texts, [""; 0]),
        }
        let seen = inner.requests().remove(0);
        assert_eq!(seen.call.values.get::<Local>(), Some(&Local(42)));
    }
}
