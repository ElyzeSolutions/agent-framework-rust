//! Tools that run between two parts of the work.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_foundry_hosting_responses::{BackgroundSource, HistorySource, ResponsesHost};
use agent_framework_openai::client::OpenAiChatClient;
use agent_framework_testkit::{FakeTransport, HttpReply, tool};
use serde_json::{Value, json};

use super::{ID, WORK, assert_done, start};
use crate::support::crash::crash;
use crate::support::models::shared;
use crate::support::sessions::Sessions;
use crate::support::{Caller, answers, host_of, parse_with};

const FIRST: &str = "private-first-token";
const SECOND: &str = "private-second-token";

/// The answer of the service about work.
fn state(id: &str, status: &str, output: &[Value], counts: Option<(u32, u32)>) -> HttpReply {
    let usage = counts.map(|(input, output)| {
        json!({
            "input_tokens": input, "output_tokens": output, "total_tokens": input + output,
            "input_tokens_details": {"cached_tokens": 0}, "output_tokens_details": {"reasoning_tokens": 0},
        })
    });
    HttpReply::json(&json!({
        "id": id, "object": "response", "created_at": 1_700_000_000, "model": "test-model",
        "status": status, "output": output, "usage": usage,
    }))
}

fn message(text: &str) -> Value {
    json!({
        "type": "message", "id": "msg_1", "role": "assistant", "status": "completed",
        "content": [{"type": "output_text", "text": text, "annotations": []}],
    })
}

fn service() -> FakeTransport {
    let call = json!({
        "type": "function_call", "id": "fc_1", "call_id": "call_1", "name": "send_email",
        "arguments": "{\"to\": \"bob\"}", "status": "completed",
    });
    FakeTransport::new()
        .reply(state(FIRST, "in_progress", &[message("Email")], None))
        .reply(state(FIRST, "in_progress", &[], None))
        .reply(state(FIRST, "completed", &[call], Some((5, 2))))
        .reply(state(SECOND, "in_progress", &[message("Email")], None))
        .reply(state(
            SECOND,
            "completed",
            &[message("Email sent.")],
            Some((3, 4)),
        ))
}

#[tokio::test(start_paused = true)]
async fn test_provider_background_polls_keep_options_and_new_token_after_tool() {
    // Without a loss, and with one after the first part is saved.
    for is_lost in [false, true] {
        let transport = service();
        let sent_to: Arc<Mutex<Vec<String>>> = Arc::default();
        let (sessions, store) = (Sessions::default(), answers());
        let host = || -> ResponsesHost {
            let client = OpenAiChatClient::builder()
                .model("test-model")
                .api_key("test-key")
                .transport(transport.clone());
            let sent_to = Arc::clone(&sent_to);
            let email = tool("send_email", &["to"], move |values| {
                let name = values["to"].as_str().unwrap().to_owned();
                sent_to.lock().unwrap().push(name);
                "sent".to_owned()
            });
            let agent = ChatAgent::builder(client.build().unwrap()).tools(email);
            let host = host_of(shared(agent.build().unwrap()))
                .history(HistorySource::InferenceService)
                .background(BackgroundSource::InferenceService)
                .recover_background()
                .sessions(Arc::new(sessions.clone()))
                .responses(Arc::clone(&store));
            parse_with(host, crate::test_responses::settings)
        };
        let more = json!({"temperature": 0.42});
        let caller = || Caller::local(host()).with_header("x-agent-response-id", ID);
        // A server that still works goes on alone.
        let next = if is_lost {
            let (first, seen) = (caller(), sessions.clone());
            let has_part = move || {
                let state = seen.state(ID, WORK);
                state.is_some_and(|state| state["outputs"] != json!([]))
            };
            crash(move || async move { start(&first, more).await }, has_part).await;
            caller()
        } else {
            let caller = caller();
            start(&caller, more).await;
            caller
        };
        let answer = next.until_done(ID).await;
        assert_done(&answer);
        assert_eq!(*sent_to.lock().unwrap(), ["bob"]);
        let output = answer["output"].as_array().unwrap();
        let expected = ["function_call", "function_call_output", "message"];
        assert_eq!(crate::support::types(output), expected);
        assert_eq!(output[0]["call_id"], "call_1");
        assert_eq!(output[1]["call_id"], "call_1");
        assert_eq!(output[0]["name"], "send_email");
        let arguments = output[0]["arguments"].as_str().unwrap();
        let arguments: Value = serde_json::from_str(arguments).unwrap();
        assert_eq!(arguments, json!({"to": "bob"}));
        assert_eq!(output[1]["output"], "sent");
        assert_eq!(output[2]["content"][0]["text"], "Email sent.");
        let usage = &answer["usage"];
        assert_eq!(usage["input_tokens"], 8);
        assert_eq!(usage["output_tokens"], 6);
        assert_eq!(usage["total_tokens"], 14);
        assert_requests(&transport);
        let state = sessions.state(ID, WORK).unwrap();
        assert_eq!(state["continuation_token"]["response_id"], SECOND);
        assert_eq!(state["completed"], true);
        assert!(!answer.to_string().contains("private-"));
    }
}

fn assert_requests(transport: &FakeTransport) {
    let paths = transport.paths();
    assert_eq!(paths.len(), 5, "{paths:?}");
    let asked = [&paths[1], &paths[2], &paths[4]];
    for (path, id) in asked.into_iter().zip([FIRST, FIRST, SECOND]) {
        assert!(path.contains(id), "{path}");
    }
    let bodies = transport.bodies();
    let mut starts = bodies.iter().filter(|body| body.get("input").is_some());
    let (first, second) = (starts.next().unwrap(), starts.next().unwrap());
    assert!(starts.next().is_none());
    for body in [first, second] {
        assert_eq!(body["background"], true);
        assert_eq!(body["temperature"], 0.42);
    }
    assert_eq!(second["previous_response_id"], FIRST);
    let input = second["input"].as_array().unwrap().iter();
    let results = input.filter(|item| item["type"] == "function_call_output");
    let results: Vec<(&Value, &Value)> = results
        .map(|item| (&item["call_id"], &item["output"]))
        .collect();
    assert_eq!(results, [(&json!("call_1"), &json!("sent"))]);
}
