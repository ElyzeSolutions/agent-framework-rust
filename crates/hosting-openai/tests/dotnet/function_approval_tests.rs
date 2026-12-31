use agent_framework_agent::ChatAgent;
use agent_framework_core::Tool;
use agent_framework_core::types::Content;
use agent_framework_hosting::{AgentState, Agents};
use agent_framework_hosting_openai::responses::ResponsesServer;
use agent_framework_testkit::{Act, FakeClient, ScriptedAgent, agent_update, answer, say, tool};
use serde_json::{Value, json};

use crate::server::{hosting, id, kinds, of, site_of, text, with_conversations};
use crate::site::Site;

fn question(id: &str, call: &str, name: &str, arguments: &Value) -> Content {
    Content::approval_request(
        id,
        Content::function_call(call, name, arguments.to_string()),
    )
}

async fn events_of(contents: Vec<Content>) -> Vec<Value> {
    let agent = ScriptedAgent::new(Act::Stream(vec![agent_update(Some("m"), contents)]));
    hosting(agent).stream(json!({"input": "test"})).await
}

/// The finished items of a kind.
fn items<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    let items = of(events, "response.output_item.done")
        .into_iter()
        .map(|event| &event["item"]);
    items.filter(|item| item["type"] == kind).collect()
}

fn arguments(item: &Value) -> Value {
    serde_json::from_str(item["arguments"].as_str().unwrap()).unwrap()
}

#[tokio::test]
async fn function_approval_request_generates_correct_event_success_async() {
    let given = json!({"location": "Seattle", "unit": "celsius"});
    let events = events_of(vec![question("req-123", "call-abc", "get_weather", &given)]).await;
    let asked = items(&events, "mcp_approval_request");
    assert_eq!(asked[0]["id"], "req-123");
    assert_eq!(asked[0]["name"], "get_weather");
    assert_eq!(arguments(asked[0]), given);
}

#[tokio::test]
async fn function_approval_request_with_complex_arguments_generates_correct_event_success_async() {
    let given = json!({"expression": "2+2", "precision": 2, "options": {"decimal": true}});
    let events = events_of(vec![question("req-456", "call-def", "calculate", &given)]).await;
    assert_eq!(arguments(items(&events, "mcp_approval_request")[0]), given);
}

#[tokio::test]
async fn function_approval_request_without_arguments_emits_empty_arguments_object_async() {
    let call = Content::function_call("call-1", "get_time", "");
    let events = events_of(vec![Content::approval_request("request-1", call)]).await;
    assert_eq!(
        arguments(items(&events, "mcp_approval_request")[0]),
        json!({})
    );
}

#[tokio::test]
async fn function_approval_request_emits_correct_event_sequence_success_async() {
    let events = events_of(vec![question(
        "req-1",
        "call-1",
        "test_function",
        &json!({}),
    )])
    .await;
    let expected = [
        "response.created",
        "response.in_progress",
        "response.output_item.added",
        "response.output_item.done",
        "response.completed",
    ];
    assert_eq!(kinds(&events), expected);
}

#[tokio::test]
async fn function_approval_request_sequence_numbers_are_correct_success_async() {
    let events = events_of(vec![question("req-1", "call-1", "test", &json!({}))]).await;
    for (number, event) in events.iter().enumerate() {
        assert_eq!(event["sequence_number"], number);
    }
}

#[tokio::test]
async fn mixed_content_approval_request_and_text_generates_multiple_events_success_async() {
    let words = Content::text("I need approval for this function:");
    let events = events_of(vec![words, question("req-1", "call-1", "test", &json!({}))]).await;
    assert_eq!(items(&events, "message").len(), 1);
    assert_eq!(items(&events, "mcp_approval_request").len(), 1);
}

#[tokio::test]
async fn mixed_content_multiple_approval_requests_generates_multiple_events_success_async() {
    let first = question("req-multi-1", "call-1", "function1", &json!({}));
    let second = question("req-multi-2", "call-2", "function2", &json!({}));
    let events = events_of(vec![first, second]).await;
    let asked = items(&events, "mcp_approval_request");
    let ids: Vec<_> = asked
        .iter()
        .map(|item| item["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["req-multi-1", "req-multi-2"]);
}

/// A model that wants the weather, and then says something.
struct Weather {
    client: FakeClient,
    tool: Tool,
}

impl Weather {
    fn new() -> Self {
        let call = |id: &str| {
            answer(vec![Content::function_call(
                id,
                "get_weather",
                "{\"location\":\"Seattle\"}",
            )])
        };
        let tool = tool("get_weather", &["location"], |values| {
            format!("Sunny in {}", values["location"].as_str().unwrap())
        });
        Self {
            client: FakeClient::new([call("call-1"), call("call-2")])
                .then(say("Decision processed")),
            tool: tool.needs_approval(),
        }
    }

    /// One question, and then the words.
    fn once() -> Self {
        let mut weather = Self::new();
        let call = Content::function_call("call-1", "get_weather", "{\"location\":\"Seattle\"}");
        weather.client = FakeClient::new([answer(vec![call]), say("Decision processed")]);
        weather
    }

    fn agent(&self) -> ChatAgent {
        let agent = ChatAgent::builder(self.client.clone()).name("weather");
        agent.tools(self.tool.clone()).build().unwrap()
    }
}

/// Asks for the weather. Gives the answer and the id of the question.
async fn ask(site: &Site, body: Value) -> (Value, String) {
    let events = site.stream(body).await;
    let asked = items(&events, "mcp_approval_request");
    assert_eq!(asked.len(), 1, "{events:?}");
    let id = asked[0]["id"].as_str().unwrap().to_owned();
    (events.last().unwrap()["response"].clone(), id)
}

fn decision(question: &str, approve: bool) -> Value {
    json!([{"type": "mcp_approval_response", "approval_request_id": question, "approve": approve}])
}

/// .NET says here that it has no store for sessions. A server in Rust always has one, so it says that nobody asked.
#[tokio::test]
async fn function_approval_response_without_session_store_returns_bad_request_async() {
    let weather = Weather::once();
    let site = hosting(weather.agent());
    let body = json!({"input": decision("request-1", true)});
    let message = site.post("/responses", &body).await.error(400);
    assert!(
        message.contains("does not match a pending approval request"),
        "{message}"
    );
    assert_eq!((weather.client.calls(), weather.tool.call_count()), (0, 0));
}

#[tokio::test]
async fn function_approval_response_unknown_or_cross_session_request_id_returns_bad_request_before_execution_async()
 {
    let weather = Weather::new();
    let site = hosting(weather.agent());
    let (first, question) = ask(&site, json!({"input": "What is the weather?"})).await;
    let (second, _) = ask(&site, json!({"input": "And elsewhere?"})).await;

    for (after, question) in [(&first, "unknown-request"), (&second, question.as_str())] {
        let body = json!({"input": decision(question, true), "previous_response_id": id(after)});
        let message = site.post("/responses", &body).await.error(400);
        assert!(
            message.contains("does not match a pending approval request"),
            "{message}"
        );
    }
    assert_eq!((weather.client.calls(), weather.tool.call_count()), (2, 0));
}

#[tokio::test]
async fn function_approval_response_invalid_payload_returns_bad_request_before_execution_async() {
    let weather = Weather::once();
    let site = hosting(weather.agent());
    let (asked, question) = ask(&site, json!({"input": "What is the weather?"})).await;
    let given = [
        json!({"approval_request_id": question}),
        json!({"approval_request_id": question, "approve": "true"}),
        json!({"approval_request_id": question, "approve": 1}),
        json!({"approval_request_id": question, "approve": null}),
        json!({"approval_request_id": 7, "approve": true}),
        json!({"approve": true}),
    ];
    for mut item in given {
        item["type"] = json!("mcp_approval_response");
        let body = json!({"input": [item], "previous_response_id": id(&asked)});
        site.post("/responses", &body).await.error(400);
    }
    assert_eq!((weather.client.calls(), weather.tool.call_count()), (1, 0));
}

#[tokio::test]
async fn function_approval_response_pending_execution_resumes_across_responses_async() {
    for case in 0..16 {
        let has = |bit: u32| case & (1 << bit) != 0;
        let (by_name, in_conversation, approved, streams) = (has(0), has(1), has(2), has(3));
        let weather = Weather::once();
        let state = AgentState::new(weather.agent());
        let site = if in_conversation {
            with_conversations(weather.agent())
        } else if by_name {
            site_of(&ResponsesServer::choosing(
                Agents::new().with(state).unwrap(),
            ))
        } else {
            site_of(&ResponsesServer::new(state))
        };
        let mut body =
            json!({"input": "What is the weather in Seattle?", "agent": {"name": "weather"}});
        if in_conversation {
            body["conversation"] = json!(site.new_conversation().await);
        }
        let (asked, question) = ask(&site, body.clone()).await;

        body["input"] = decision(&question, approved);
        if !in_conversation {
            body["previous_response_id"] = asked["id"].clone();
        }
        let words = if streams {
            text(&site.stream(body).await.last().unwrap()["response"])
        } else {
            text(&site.respond(body).await)
        };

        assert_eq!(words, "Decision processed");
        assert_eq!(weather.tool.call_count(), u32::from(approved));
        let requests = weather.client.requests();
        assert_eq!(requests.len(), 2);
        let questions = requests[1].messages.visible();
        let questions = questions.filter(|message| message.text().contains("weather in Seattle"));
        assert_eq!(questions.count(), 1);
    }
}

/// Two answers to one question would run the call two times.
#[tokio::test]
async fn an_approval_counts_one_time() {
    let weather = Weather::once();
    let site = hosting(weather.agent());
    let (asked, question) = ask(&site, json!({"input": "What is the weather?"})).await;
    let body = json!({"input": decision(&question, true), "previous_response_id": id(&asked)});
    let (first, second) = tokio::join!(
        site.post("/responses", &body),
        site.post("/responses", &body)
    );
    let mut statuses = [first.status, second.status];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 400]);
    site.post("/responses", &body).await.error(400);
    assert_eq!(weather.tool.call_count(), 1);

    // Without an answer the caller can still go on beside it.
    let body = json!({"input": "Never mind", "previous_response_id": id(&asked)});
    assert_eq!(site.post("/responses", &body).await.status, 200);
}
