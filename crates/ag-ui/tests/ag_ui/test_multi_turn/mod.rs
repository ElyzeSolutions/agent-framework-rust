//! Two turns: the client sends back what it got.

mod service;
mod workflow;

use agent_framework_ag_ui::{AgUiAgent, PredictState};

use crate::support::*;

/// Plays two turns. The second one has the messages of the first one, and this text.
async fn two_turns(thread: &str, contents: &[Value], texts: [&str; 2]) -> [Value; 2] {
    let agent = AgUiAgent::new(Stub::new(&updates(contents)));
    let first = in_run(thread, "run-1", &user(texts[0])["messages"]);
    let first = play(&agent, &first).await;
    let messages = chain(&[messages_in(&first), user(texts[1])["messages"].clone()]);
    let second = play(&agent, &in_run(thread, "run-2", &messages)).await;
    sound(&first);
    sound(&second);
    [first, second]
}

#[tokio::test]
async fn test_basic_multi_turn_chat() {
    let contents = [said("Hello! How can I help?")];
    let [_, second] = two_turns("thread-multi", &contents, ["Hi there", "Tell me more"]).await;
    let roles = each(&messages_in(&second), "role");
    assert_eq!(roles, json!(["user", "assistant", "user", "assistant"]));
}

#[tokio::test]
async fn test_tool_call_history_round_trips() {
    let contents = [
        called("get_weather", "call-1", r#"{"city": "SF"}"#),
        gave("call-1", "72°F"),
        said("It's warm!"),
    ];
    let texts = ["What's the weather?", "What about tomorrow?"];
    let [first, _] = two_turns("thread-tool-multi", &contents, texts).await;
    let roles = each(&messages_in(&first), "role");
    assert_eq!(roles, json!(["user", "assistant", "tool", "assistant"]));
}

#[tokio::test]
async fn test_approval_interrupt_resume_round_trip() {
    let steps = json!([{"description": "Execute task", "status": "enabled"}]);
    let arguments = dumps(&json!({"steps": steps}));
    let contents = [called("generate_task_steps", "call-steps", arguments)];
    let options = with_fields(&[("tasks", "array")]).predict(PredictState::new(
        "tasks",
        "generate_task_steps",
        "steps",
    ));
    let agent = AgUiAgent::with_options(Stub::new(&updates(&contents)), options);
    let input = |run: &str, messages: &Value| {
        let mut input = in_run("thread-approval-multi", run, messages);
        input["state"] = json!({"tasks": []});
        input
    };

    let asked = user("Plan my tasks")["messages"].clone();
    let first = play(&agent, &input("run-1", &asked)).await;
    bookends(&first);
    calls_balanced(&first);
    assert!(len(&interrupts_in(&first)) > 0);
    let starts = of_type(&first, "TOOL_CALL_START");
    let confirm = items(&starts).find(|event| event["toolCallName"] == "confirm_changes");
    let id = &confirm.expect("a question")["toolCallId"];
    let arguments = of_type(&first, "TOOL_CALL_ARGS");
    let arguments = items(&arguments).find(|event| event["toolCallId"] == *id);

    let function = json!({"name": "confirm_changes", "arguments": arguments.unwrap()["delta"]});
    let answer = dumps(&json!({"accepted": true, "steps": steps}));
    let answered = json!([
        {"role": "assistant", "tool_calls": [{"id": id, "type": "function", "function": function}]},
        {"role": "tool", "toolCallId": id, "content": answer},
    ]);
    let second = play(&agent, &input("run-2", &chain(&[asked, answered]))).await;
    sound(&second);
    has_type(&second, "TEXT_MESSAGE_CONTENT");
    is_over(&second);
}
