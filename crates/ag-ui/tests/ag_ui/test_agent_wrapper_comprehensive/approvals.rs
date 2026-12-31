//! A question in one run, and the answer in the next one.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{AgUiAgent, ApprovalOwner, NewApproval, RequestFacts};
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::JsonMap;
use agent_framework_core::{ContextProvider, Tool, ToolContext, Values};
use agent_framework_testkit::{FakeClient, tool};

use crate::support::*;

fn yes() -> Value {
    json!({"accepted": true})
}

#[tokio::test]
async fn test_approval_resume_with_context_provider_preserves_function_invocation_kwargs() {
    struct NoOp;
    impl ContextProvider for NoOp {
        fn id(&self) -> &'static str {
            "context"
        }
    }

    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let run = move |_: JsonMap, context: ToolContext| {
        let user = context.values.json("user_id").cloned();
        log.lock().unwrap().push((user, context.session.is_some()));
        std::future::ready("executed")
    };
    let action = Tool::with_schema("sensitive_action", "", json!({"type": "object"}), run);
    let client = FakeClient::new([
        calls("sensitive_action", "call-sensitive", "{}"),
        says("Done"),
    ]);
    let agent = ChatAgent::builder(client)
        .name("test_agent")
        .tools(action.needs_approval())
        .provider(NoOp);
    let agent = AgUiAgent::new(agent.build().unwrap());
    let thread = "context-provider-runtime-kwargs";
    let context = || RequestFacts::new().values(Values::new().with_json("user_id", "user-123"));

    let events = play_as(&agent, &user_in(thread, "do it"), context()).await;
    let answer = answer_in(thread, &question_id(&events), &yes());
    let events = play_as(&agent, &answer, context()).await;

    assert_eq!(*seen.lock().unwrap(), [(Some(json!("user-123")), true)]);
    let results = of_type(&events, "TOOL_CALL_RESULT");
    assert_eq!(each(&results, "toolCallId"), json!(["call-sensitive"]));
    assert_eq!(each(&results, "content"), json!(["executed"]));
}

#[tokio::test]
async fn test_function_approval_mode_executes_tool() {
    let time = tool("get_datetime", &[], |_| "2025/12/01 12:00:00".into());
    let client = FakeClient::new([
        calls("get_datetime", "call_get_datetime_123", "{}"),
        says("Processing completed"),
    ]);
    let agent = screen(&client, time.needs_approval());
    let thread = "thread-approval-exec";

    let events = play(&agent, &user_in(thread, "What time is it?")).await;
    assert_eq!(len(&custom(&events, "function_approval_request")), 1);

    let events = play(&agent, &answer_in(thread, &question_id(&events), &yes())).await;
    assert_eq!(len(&of_type(&events, "RUN_STARTED")), 1);
    assert_eq!(len(&of_type(&events, "RUN_FINISHED")), 1);
    let results = of_type(&events, "TOOL_CALL_RESULT");
    assert_eq!(len(&results), 1);
    assert_eq!(results[0]["toolCallId"], "call_get_datetime_123");
    assert_eq!(results[0]["content"], "2025/12/01 12:00:00");
    for kind in ["TOOL_CALL_START", "TOOL_CALL_ARGS", "TOOL_CALL_END"] {
        assert_eq!(of_type(&events, kind), json!([]));
    }

    let contents = contents_in(&model_messages(&client));
    let results = of_type(&contents, "function_result");
    assert_eq!(each(&results, "call_id"), json!(["call_get_datetime_123"]));
    assert_eq!(each(&results, "result"), json!(["2025/12/01 12:00:00"]));
}

#[tokio::test]
async fn test_function_approval_mode_rejection() {
    let delete = tool("delete_all_data", &[], |_| "All data deleted".into());
    let client = FakeClient::new([says("Operation cancelled")]);
    let agent = screen(&client, delete.needs_approval());
    let thread = "thread-rejection-test";
    let id = "call_delete_123";
    let question = NewApproval::new(
        ApprovalOwner::Local,
        at(thread),
        id,
        id,
        "delete_all_data",
        "{}",
    );
    agent.approvals().ask(question).unwrap();

    let no = json!({"accepted": false});
    let events = play(&agent, &answer_in(thread, &id.into(), &no)).await;

    assert_eq!(len(&of_type(&events, "RUN_FINISHED")), 1);
    let contents = contents_in(&model_messages(&client));
    let results = of_type(&contents, "function_result");
    assert_eq!(each(&results, "call_id"), json!([id]));
    let text = "Error: Tool call invocation was rejected by user.";
    assert_eq!(each(&results, "result"), json!([text]));
}

#[tokio::test]
async fn test_approval_replay_is_blocked() {
    let action = tool("sensitive_action", &[], |_| "executed".into()).needs_approval();
    let client = FakeClient::new([
        calls("sensitive_action", "call_sens_001", "{}"),
        says("Done"),
    ]);
    let agent = screen(&client, &action);
    let thread = "thread-replay-test";

    let events = play(&agent, &user_in(thread, "do it")).await;
    assert_eq!(len(&custom(&events, "function_approval_request")), 1);
    let id = question_id(&events);
    assert!(waits(&agent, thread, &id));

    let answer = answer_in(thread, &id, &yes());
    play(&agent, &answer).await;
    assert_eq!(action.call_count(), 1);
    assert!(!waits(&agent, thread, &id));

    play(&agent, &answer).await;
    assert_eq!(action.call_count(), 1);
}

#[tokio::test]
async fn test_approval_resolves_with_client_or_provider_thread_id() {
    for (first, second) in [
        ("client-thread", "provider-conversation"),
        ("provider-conversation", "client-thread"),
    ] {
        let action = tool("sensitive_action", &[], |_| "executed".into()).needs_approval();
        let client = FakeClient::new([
            reply(&[json!({
                "contents": [call("sensitive_action", "call_sensitive", "{}")],
                "conversation_id": "provider-conversation",
            })]),
            says("Done"),
        ]);
        let agent = screen(&client, &action);

        let events = play(&agent, &user_in("client-thread", "do it")).await;
        let id = question_id(&events);
        assert!(waits(&agent, "client-thread", &id));
        assert!(waits(&agent, "provider-conversation", &id));

        play(&agent, &answer_in(first, &id, &yes())).await;
        assert_eq!(action.call_count(), 1);
        assert!(!waits(&agent, "client-thread", &id));
        assert!(!waits(&agent, "provider-conversation", &id));

        let events = play(&agent, &answer_in(second, &id, &yes())).await;
        assert_eq!(action.call_count(), 1);
        let results = of_type(&events, "TOOL_CALL_RESULT");
        assert_eq!(each(&results, "toolCallId"), json!(["call_sensitive"]));
        assert_eq!(each(&results, "content"), json!(["executed"]));
        assert_eq!(of_type(&events, "RUN_ERROR"), json!([]));

        let changed = json!({"accepted": true, "forged": true});
        for payload in [json!({"accepted": false}), changed] {
            let events = play(&agent, &answer_in(second, &id, &payload)).await;
            assert_eq!(action.call_count(), 1);
            let errors = of_type(&events, "RUN_ERROR");
            assert_eq!(each(&errors, "code"), json!(["APPROVAL_RESUME_INVALID"]));
        }
    }
}
