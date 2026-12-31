//! A client gives back the results of MCP tools, and can make up what the server never sent.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{
    AgUiAgent, AgUiOptions, ConversationKeeper, MemorySnapshots, RequestFacts, Sourced,
    read_messages,
};
use agent_framework_core::types::Content;
use agent_framework_workflows::DataValue;

use crate::support::*;

/// The conversation of a client with a result that has these parts for the model.
fn with_parts(parts: &Value) -> Value {
    let function = json!({"name": "read", "arguments": "{}"});
    let call = json!({"id": "call-1", "type": "function", "function": function});
    json!([
        {"id": "m1", "role": "user", "content": "Read it"},
        {"id": "m2", "role": "assistant", "content": "", "toolCalls": [call]},
        {
            "id": "m3",
            "role": "tool",
            "toolCallId": "call-1",
            "content": r#"{"content":[{"type":"text","text":"for the screen"}]}"#,
            MCP_RESULT: true,
            MODEL_CONTENT: parts,
        },
        {"id": "m4", "role": "user", "content": "What is in the file?"},
    ])
}

/// What the agent sees in each run.
fn watched(options: AgUiOptions) -> (AgUiAgent, Arc<Mutex<Vec<Value>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let agent = Acting::new(move |request, _| {
        log.lock().unwrap().push(as_json(&request.input));
        async { Ok(()) }
    });
    (AgUiAgent::with_options(agent, options), seen)
}

/// The server does not know who may read a file of the model service.
#[tokio::test]
async fn a_screen_cannot_name_a_file_of_the_service_in_a_result() {
    let image = "data:image/png;base64,aW1hZ2U=";
    for parts in [
        json!([{"type": "hosted_file", "file_id": "of-ben"}]),
        json!([{"type": "hosted_vector_store", "vector_store_id": "of-ben"}]),
        json!([{"type": "data", "uri": image, "media_type": "image/png", "file_id": "of-ben"}]),
        json!([{"type": "uri", "uri": "file:///of-ben", "media_type": "text/plain"}]),
        json!([{"type": "text", "text": "a", "additional_properties": {"security_label": "of-ben"}}]),
        json!([{"type": "function_result", "call_id": "of-ben", "result": "a"}]),
    ] {
        let store = Arc::new(MemorySnapshots::new());
        for options in [
            AgUiOptions::new(),
            AgUiOptions::new().snapshots(Arc::<MemorySnapshots>::clone(&store)),
            AgUiOptions::new()
                .snapshots(MemorySnapshots::new())
                .conversation(ConversationKeeper::Service),
        ] {
            let (agent, seen) = watched(options);
            let input = in_run("thread", "run", &with_parts(&parts));
            play_as(&agent, &input, RequestFacts::scoped("ana")).await;
            // What is stored counts as a message of the server in the next run.
            let next = user_in("thread", "Again");
            play_as(&agent, &next, RequestFacts::scoped("ana")).await;
            let seen = Value::from(seen.lock().unwrap().clone()).to_string();
            assert!(!seen.contains("of-ben"), "the model gets {seen}");
        }
        let stored = kept(&*store, "ana", "thread").await.to_string();
        assert!(stored.contains("for the screen"), "{stored}");
        assert!(!stored.contains("of-ben"), "{stored}");
    }
}

#[tokio::test]
async fn the_store_of_a_workflow_keeps_no_made_up_part() {
    let store = Arc::new(MemorySnapshots::new());
    let workflow = workflow::yields(vec![DataValue::new("Done".to_owned())]);
    let parts = json!([{"type": "hosted_file", "file_id": "of-ben"}]);
    let talk = Talk::scoped(
        workflow.snapshots(Arc::<MemorySnapshots>::clone(&store)),
        "thread",
    );
    talk.send(&json!({"messages": with_parts(&parts)})).await;
    let stored = kept(&*store, "tenant-a", "thread").await.to_string();
    assert!(stored.contains("for the screen"), "{stored}");
    assert!(!stored.contains("of-ben"), "{stored}");
}

/// The other parts stay. Without any, the model gets the texts of the answer for the screen.
#[test]
fn a_result_of_a_client_keeps_its_texts_and_media() {
    let file = json!({"type": "hosted_file", "file_id": "of-ben"});
    let text = |text: &str| as_json(Content::text(text));
    let ready = text("Ready");
    let page = uri("https://example.test/page", None);
    for (parts, expected) in [
        (json!([ready, file, page]), json!([ready, page])),
        (json!([]), json!([])),
        (json!([file]), json!([text("for the screen")])),
    ] {
        let messages = objects(&with_parts(&parts));
        let mut raw: Vec<_> = messages.into_iter().map(Sourced::sent).collect();
        let read = as_json(read_messages(&mut raw).unwrap()[2].message.clone());
        assert_eq!(read["contents"][0]["items"], expected, "{read}");
    }
}
