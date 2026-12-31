//! A person confirms what the model wrote into the state.

use agent_framework_ag_ui::{AgUiAgent, AgUiOptions, PredictState};

use crate::support::*;

fn writes(calls: &Value) -> Stub {
    Stub::new(&json!([{"contents": calls, "role": "assistant"}]))
}

#[tokio::test]
async fn test_predictive_confirmation_run_finished_interrupt_links_tool_call() {
    let stub = writes(&json!([call(
        "write_doc",
        "call_write_doc",
        json!({"content": "Draft"})
    )]));
    let rule = PredictState::new("document", "write_doc", "content");
    let agent = AgUiAgent::with_options(stub, AgUiOptions::new().predict(rule));
    let input = in_run(
        "thread-confirm",
        "run-confirm",
        &user("Write a draft")["messages"],
    );
    let events = play(&agent, &input).await;

    let finished = of_type(&events, "RUN_FINISHED");
    assert_eq!(len(&finished), 1);
    assert!(!has(&finished[0], "interrupt"));
    let interrupt = &finished[0]["outcome"]["interrupts"][0];
    assert_eq!(interrupt["reason"], "tool_call");
    assert_eq!(interrupt["toolCallId"], "call_write_doc");
    assert_eq!(
        interrupt["message"],
        "Approve the proposed changes from write_doc?"
    );
    let fields = &interrupt["responseSchema"]["properties"];
    assert_eq!(fields["accepted"]["type"], "boolean");
    assert_eq!(fields["steps"]["type"], "array");
    let about = &interrupt["metadata"]["agent_framework"];
    assert_eq!(about["confirmation_tool_call_id"], interrupt["id"]);
    assert_eq!(
        about["function_call"],
        json!({"call_id": "call_write_doc", "name": "write_doc", "arguments": {"content": "Draft"}})
    );

    let starts = of_type(&events, "TOOL_CALL_START");
    let confirm = items(&starts)
        .find(|event| event["toolCallName"] == "confirm_changes")
        .unwrap();
    let messages = &last(&of_type(&events, "MESSAGES_SNAPSHOT"))["messages"];
    let with_calls = items(messages)
        .find(|message| {
            message
                .get("tool_calls")
                .or(message.get("toolCalls"))
                .is_some()
        })
        .unwrap();
    assert_eq!(confirm["parentMessageId"], with_calls["id"]);
}

#[tokio::test]
async fn test_run_agent_stream_accumulates_multiple_confirm_interrupts() {
    let stub = writes(&json!([
        call(
            "generate_tasks",
            "call-tasks",
            dumps(&json!({"steps": [{"description": "Task 1"}]}))
        ),
        call(
            "generate_notes",
            "call-notes",
            dumps(&json!({"items": [{"description": "Note 1"}]}))
        ),
    ]));
    let options = with_fields(&[("tasks", "array"), ("notes", "array")])
        .predict(PredictState::new("tasks", "generate_tasks", "steps"))
        .predict(PredictState::new("notes", "generate_notes", "items"));
    let mut input = in_run(
        "thread-multi",
        "run-multi",
        &user("Generate tasks and notes")["messages"],
    );
    input["state"] = json!({"tasks": [], "notes": []});
    let events = play(&AgUiAgent::with_options(stub, options), &input).await;

    let finished = last(&of_type(&events, "RUN_FINISHED"));
    assert!(!has(&finished, "interrupt"));
    assert_eq!(finished["outcome"]["type"], "interrupt");
    let interrupts = &finished["outcome"]["interrupts"];
    let name = |interrupt: &Value| {
        interrupt["metadata"]["agent_framework"]["value"]["function_call"]["name"].clone()
    };
    let names: Value = items(interrupts).map(name).collect();
    assert_eq!(names, json!(["generate_tasks", "generate_notes"]));
}

#[tokio::test]
async fn test_malformed_json_in_confirm_args_skips_confirmation() {
    for (arguments, questions) in [("{ invalid json }", 0), (r#"{"content": "hello"}"#, 1)] {
        let stub = writes(&json!([call("write_doc", "call_1", arguments)]));
        let rule = PredictState::new("document", "write_doc", "content");
        let agent = AgUiAgent::with_options(stub, AgUiOptions::new().predict(rule));
        let events = play(&agent, &user("Write")).await;

        let interrupts = &last(&events)["outcome"]["interrupts"];
        assert_eq!(items(interrupts).count(), questions, "{arguments}");
    }
}

#[tokio::test]
async fn test_run_agent_stream_delivers_annotations_before_run_finished() {
    let citation = json!({
        "type": "citation",
        "title": "Document",
        "url": "https://example.sharepoint.com/document.pdf",
        "annotated_regions": [{"type": "text_span", "start_index": 0, "end_index": 6}],
    });
    let stub = Stub::new(&json!([
        {"role": "assistant", "contents": [{"type": "text", "text": "Answer"}]},
        {"role": "assistant", "contents": [{"type": "text", "text": "", "annotations": [citation]}]},
    ]));
    let input = in_run(
        "thread-citations",
        "run-citations",
        &user("Find the document.")["messages"],
    );
    let events = play(&AgUiAgent::new(stub), &input).await;

    let citations = custom(&events, "annotations");
    assert_eq!(len(&citations), 1);
    let text = &of_type(&events, "TEXT_MESSAGE_CONTENT")[0];
    assert_eq!(citations[0]["value"]["messageId"], text["messageId"]);
    assert_eq!(citations[0]["value"]["annotations"], json!([citation]));
    let place = |event: &Value| items(&events).position(|other| other == event);
    assert!(place(&citations[0]) < place(&of_type(&events, "RUN_FINISHED")[0]));
}
