//! What the model gets after an answer, and middleware around a run.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{AgentContext, MiddlewareSet, from_fn};
use agent_framework_foundry_hosting::AgentSource;
use agent_framework_foundry_hosting_responses::ResponsesRequest;
use agent_framework_openai::client::OpenAiChatClient;
use agent_framework_testkit::{FakeTransport, HttpReply};
use serde_json::{Value, json};

use crate::support::cites::{FILE_SEARCH, WEB_SEARCH, found};
use crate::support::models::{chat, recording, shared};
use crate::support::{Caller, bare, host_of, of_type};

fn sse(events: Vec<Value>) -> HttpReply {
    let frame = |event: Value| {
        format!(
            "event: {}\ndata: {event}\n\n",
            event["type"].as_str().unwrap()
        )
    };
    let body: String = events.into_iter().map(frame).collect();
    HttpReply::status(http::StatusCode::OK, body).with_header("content-type", "text/event-stream")
}

/// Gives this search first, and then an answer without a word. It keeps nothing, so it does not take a search without its results.
fn service(item: &Value) -> FakeTransport {
    let state = |output: Value| {
        json!({
            "id": "resp_inner", "object": "response", "created_at": 0, "model": "test-model",
            "status": "completed", "output": output,
        })
    };
    let mut added = item.clone();
    added["status"] = json!("in_progress");
    if added["type"] == "file_search_call" {
        added["queries"] = json!([]);
        added.as_object_mut().unwrap().remove("results");
    } else {
        added["action"] = json!({"type": "search"});
    }
    let first = sse(vec![
        json!({"type": "response.output_item.added", "sequence_number": 1, "output_index": 0, "item": added}),
        json!({"type": "response.output_item.done", "sequence_number": 2, "output_index": 0, "item": item}),
        json!({"type": "response.completed", "sequence_number": 3, "response": state(json!([item]))}),
    ]);
    let later =
        json!({"type": "response.completed", "sequence_number": 3, "response": state(json!([]))});
    let later = HttpReply::decide(move |request| {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let is_lost =
            |item: &Value| item["type"] == "file_search_call" && item["results"].is_null();
        if body["input"].as_array().unwrap().iter().any(is_lost) {
            let error = json!({"error": {"message": "Search item not found.", "type": "invalid_request_error"}});
            return HttpReply::status(http::StatusCode::BAD_REQUEST, error.to_string());
        }
        sse(vec![later.clone()])
    });
    FakeTransport::new().reply(first).otherwise(later)
}

fn agent(transport: &FakeTransport) -> ChatAgent {
    let client = OpenAiChatClient::builder()
        .model("test-model")
        .api_key("test-key");
    let client = client.transport(transport.clone()).build().unwrap();
    ChatAgent::builder(client).build().unwrap()
}

/// `item` comes back to the service as it was, or as a text when the service cannot know it.
async fn assert_survives(item: Value, is_native: bool, is_stream: bool) {
    let transport = service(&item);
    let caller = Caller::local(host_of(shared(agent(&transport))));
    let first = caller.say("Search", is_stream).await;
    caller
        .follow("Continue", is_stream, &first)
        .await
        .complete();
    let mut expected = item.clone();
    if item.get("results").is_some_and(Value::is_null) {
        expected.as_object_mut().unwrap().remove("results");
    }
    assert_eq!(bare(&first.output()[0]), expected);
    let body = transport.bodies()[1].clone();
    let input = body["input"].as_array().unwrap();
    let replayed = of_type(input, item["type"].as_str().unwrap());
    if is_native {
        assert_eq!(replayed, [item]);
    } else {
        assert!(replayed.is_empty());
        let is_answer = |item: &&Value| item["role"] == "assistant";
        let messages: Vec<&Value> = input.iter().filter(is_answer).collect();
        assert_eq!(messages.len(), 1);
        let content = &messages[0]["content"];
        let text = content.as_str().or_else(|| content[0]["text"].as_str());
        let text: Value = serde_json::from_str(text.unwrap()).unwrap();
        assert_eq!(text, expected);
    }
    assert!(of_type(input, "function_call").is_empty());
    assert_eq!(body["store"], false);
}

#[tokio::test]
async fn test_native_search_survives_previous_response_history() {
    let file = json!({
        "type": "file_search_call", "id": FILE_SEARCH, "status": "completed", "queries": ["kestrel"],
    });
    let with = |results: Value| {
        let mut file = file.clone();
        file["results"] = results;
        file
    };
    let web = json!({
        "type": "web_search_call", "id": WEB_SEARCH, "status": "completed",
        "action": {"type": "search", "query": "kestrel"},
    });
    for is_stream in [false, true] {
        assert_survives(file.clone(), false, is_stream).await;
        assert_survives(with(Value::Null), false, is_stream).await;
        assert_survives(with(json!([])), true, is_stream).await;
        assert_survives(with(json!([found()])), true, is_stream).await;
        assert_survives(web.clone(), true, is_stream).await;
    }
}

#[tokio::test]
async fn test_factory_middleware_result_transform_wraps_the_run() {
    for fails in [false, true] {
        let recorded: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
        let log = Arc::clone(&recorded);
        let source = AgentSource::from_factory(move |request: Arc<ResponsesRequest>| {
            let log = Arc::clone(&log);
            let audit = from_fn(move |context: &mut AgentContext, next| {
                let (log, id) = (Arc::clone(&log), request.response_id.to_string());
                Box::pin(async move {
                    next.run(context).await?;
                    context.change_reply(|reply| {
                        reply.map_response(move |response| {
                            if fails {
                                return Err(Error::new(ErrorKind::Other, "audit failed"));
                            }
                            log.lock().unwrap().push((id, response.text()));
                            Ok(response)
                        })
                    });
                    Ok(())
                })
            });
            let agent = chat(&recording()).middleware(MiddlewareSet::new().with_agent(audit));
            std::future::ready(agent.build())
        });
        let reply = Caller::local(host_of(source)).say("hello", false).await;
        if fails {
            reply.assert_broken();
            assert!(recorded.lock().unwrap().is_empty());
        } else {
            assert_eq!(
                *recorded.lock().unwrap(),
                [(reply.id(), "recorded".to_owned())]
            );
        }
    }
}
