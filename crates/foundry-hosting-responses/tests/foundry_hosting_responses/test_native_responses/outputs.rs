//! What a caller sees of the outputs of a workflow, and what stays inside.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{AgentResponse, Raw};
use agent_framework_foundry_hosting::FoundryServer;
use agent_framework_testkit::{Logs, in_time};
use agent_framework_workflows::{Context, DataValue, Executor};
use serde_json::json;

use crate::support::cites::{assistant, cited, url, url_note};
use crate::support::flows::{Flows, broken, flow, says, texts};
use crate::support::graphs::{chunk, say};
use crate::support::{Caller, local, text};

#[tokio::test]
async fn test_private_executor_error_never_reaches_wire_or_native_logs() {
    let logs = Logs::start();
    let fail = |_: String, _: Context| async move {
        Err(broken("private-provider-token at /srv/private/path").into())
    };
    let flows = Flows::new(move || flow(&Executor::function("fail", fail).unwrap()));
    let reply = flows.caller().say("fail").await;
    assert_eq!(reply.answer()["status"], "failed");
    assert!(!reply.body.contains("private-provider-token"));
    let lines = logs.texts();
    assert!(
        lines
            .iter()
            .any(|line| line.contains("failed during execution"))
    );
    assert!(!lines.iter().any(|line| line.contains("private")));
}

#[tokio::test]
async fn test_shutdown_hooks_chain_with_sdk_drain() {
    let steps: Arc<Mutex<Vec<&str>>> = Arc::default();
    let step = |name| {
        let steps = Arc::clone(&steps);
        move || async move {
            steps.lock().unwrap().push(name);
            Ok(())
        }
    };
    let server = FoundryServer::from(local()).with(Flows::counting().host());
    let server = server.unwrap().on_drain(step("drain"));
    let server = server
        .on_shutdown(step("on_shutdown"))
        .on_shutdown(step("registered"));
    in_time(server.into_parts().1).await;
    assert_eq!(
        *steps.lock().unwrap(),
        ["drain", "on_shutdown", "registered"]
    );
}

#[tokio::test]
async fn test_typed_framework_output_hides_private_provider_continuation() {
    let output = AgentResponse {
        response_id: Some("private-response".to_owned()),
        raw: Raw::new(json!({"continuation_token": "private-continuation"})),
        ..AgentResponse::new(vec![say("safe")])
    };
    let flows = Flows::new(move || flow(&says(vec![DataValue::new(output.clone())], false)));
    for stream in [false, true] {
        let reply = flows.caller().send("go", json!({"stream": stream})).await;
        assert_eq!(texts(&reply.complete()), ["safe"]);
        assert!(!reply.body.contains("private-"));
        let stored = flows.caller().stored(&reply.id()).await;
        assert!(!stored.to_string().contains("private-"));
    }
}

#[tokio::test]
async fn test_completed_framework_output_preserves_adjacent_cited_text_parts() {
    let message = assistant(vec![text("See "), cited("Python", vec![url_note(0, 6)])]);
    let outputs = [
        DataValue::new(message.clone()),
        DataValue::new(vec![message.clone()]),
        DataValue::new(AgentResponse::new(vec![message])),
    ];
    for output in outputs {
        let flows = Flows::new(move || flow(&says(vec![output.clone()], false)));
        let reply = flows.caller().send("go", json!({"store": false})).await;
        let parts = reply.parts();
        let words: Vec<_> = parts.iter().map(|part| &part["text"]).collect();
        assert_eq!(words, ["See ", "Python"]);
        assert_eq!(parts[0]["annotations"], json!([]));
        assert_eq!(parts[1]["annotations"], json!([url(0, 6)]));
    }
}

#[tokio::test]
async fn test_streaming_framework_output_keeps_occurrence_relative_citation_offsets() {
    let contents = vec![text("See "), cited("Python", vec![url_note(4, 10)])];
    let output = DataValue::new(chunk(contents));
    let flows = Flows::new(move || flow(&says(vec![output.clone()], false)));
    let reply = flows.caller().send("go", json!({"store": false})).await;
    let parts = reply.parts();
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0]["text"], "See Python");
    assert_eq!(parts[0]["annotations"], json!([url(4, 10)]));
}

/// A caller without a name is not the user who has the conversation.
#[tokio::test]
async fn an_unknown_caller_has_a_state_of_its_own() {
    let flows = Flows::counting();
    let known = flows.caller().say(json!({"text": "one"}).to_string()).await;
    let nobody = Caller::local(flows.host());
    let more = json!({"previous_response_id": known.id()});
    let ticket = json!({"text": "two"}).to_string();
    let reply = nobody.say_with(&ticket, false, more).await;
    assert_eq!(reply.answer()["status"], "failed");
    assert_eq!(reply.answer()["output"], json!([]));
}
