//! Answers of a person that come as a resume.

use agent_framework_ag_ui::{AgUiAgent, ApprovalOwner, ApprovalStatus, NewApproval, find_resume};

use crate::support::*;

/// An agent and its questions about the weather, `(thread, id of the call, city)`.
fn asked(questions: &[(&str, &str, &str)]) -> (AgUiAgent, Stub) {
    let stub = Stub::new(&json!([]));
    let agent = AgUiAgent::new(stub.clone());
    for (thread, id, city) in questions {
        let arguments = json!({"city": city}).to_string();
        let thread = at(thread);
        let owner = ApprovalOwner::Local;
        let question = NewApproval::new(owner, thread, id, id, "get_weather", &arguments);
        agent.approvals().ask(question).unwrap();
    }
    (agent, stub)
}

/// The end of a run with these answers.
async fn answered(agent: &AgUiAgent, thread: &str, answers: &Value) -> Value {
    let input = json!({"thread_id": thread, "messages": [], "resume": answers});
    last(&play(agent, &input).await)
}

const WEATHER: [(&str, &str, &str); 2] = [
    ("thread-weather", "call_a", "Seattle"),
    ("thread-weather", "call_b", "Portland"),
];

fn status_of(agent: &AgUiAgent, thread: &str, id: &str) -> ApprovalStatus {
    agent.approvals().find(&at(thread), id).unwrap().status
}

#[tokio::test]
async fn test_resume_to_tool_messages_from_interrupts_payload() {
    let stub = Stub::new(&json!([]));
    let calls = json!([
        {"id": "req_1", "type": "function", "function": {"name": "ask", "arguments": "{}"}},
        {"id": "req_2", "type": "function", "function": {"name": "ask", "arguments": "{}"}},
    ]);
    let input = json!({
        "messages": [{"role": "assistant", "content": "", "tool_calls": calls}],
        "resume": {"interrupts": [
            {"id": "req_1", "value": {"chosen": true, "steps": []}},
            {"id": "req_2", "value": "plain value"},
        ]},
    });
    play(&AgUiAgent::new(stub.clone()), &input).await;

    let results = of_type(&contents_in(&stub.messages()), "function_result");
    assert_eq!(each(&results, "call_id"), json!(["req_1", "req_2"]));
    assert!(text(&results[0]["result"]).contains("\"chosen\": true"));
    assert_eq!(results[1]["result"], "plain value");
}

#[tokio::test]
async fn test_resume_to_tool_messages_skips_cancelled_entries() {
    let stub = Stub::new(&json!([]));
    let calls = json!([
        {"id": "req_1", "type": "function", "function": {"name": "ask", "arguments": "{}"}},
        {"id": "req_2", "type": "function", "function": {"name": "ask", "arguments": "{}"}},
    ]);
    let input = json!({
        "messages": [{"role": "assistant", "content": "", "tool_calls": calls}],
        "resume": [
            {"interruptId": "req_1", "value": "never", "status": "cancelled"},
            {"interruptId": "req_2", "status": "resolved", "payload": "plain value"},
        ],
    });
    let (events, error) = try_play(
        &AgUiAgent::new(stub.clone()),
        &input,
        agent_framework_ag_ui::RunContext::new(),
    )
    .await;

    assert!(error.is_none());
    assert!(!stub.messages().to_string().contains("never"), "{events}");
}

#[tokio::test]
async fn test_canonical_approval_resume_does_not_mutate_arguments_until_batch_validates() {
    let (agent, stub) = asked(&WEATHER);
    let answers = json!([
        {"interruptId": "call_a", "status": "resolved", "payload": {"accepted": true, "city": "Portland"}},
        {"interruptId": "call_b", "status": "resolved", "payload": "not an object"},
    ]);
    let end = answered(&agent, "thread-weather", &answers).await;

    assert_eq!(end["type"], "RUN_ERROR");
    assert_eq!(end["code"], "APPROVAL_RESUME_INVALID");
    assert!(stub.requests().is_empty());
    let first = agent
        .approvals()
        .find(&at("thread-weather"), "call_a")
        .unwrap();
    assert_eq!(first.question.arguments, r#"{"city":"Seattle"}"#);
    assert_eq!(first.status, ApprovalStatus::Pending);
}

#[tokio::test]
async fn test_canonical_approval_resume_does_not_cancel_until_resolved_siblings_validate() {
    let (agent, _) = asked(&WEATHER);
    let answers = json!([
        {"interruptId": "call_a", "status": "cancelled"},
        {"interruptId": "call_b", "status": "resolved", "payload": "not an object"},
    ]);
    let end = answered(&agent, "thread-weather", &answers).await;

    assert_eq!(end["code"], "APPROVAL_RESUME_INVALID");
    for id in ["call_a", "call_b"] {
        let status = status_of(&agent, "thread-weather", id);
        assert_eq!(status, ApprovalStatus::Pending);
    }
}

#[tokio::test]
async fn test_terminal_approval_retry_validates_standard_edited_arguments() {
    let (agent, stub) = asked(&WEATHER[..1]);
    let no =
        json!([{"interruptId": "call_a", "status": "resolved", "payload": {"approved": false}}]);
    answered(&agent, "thread-weather", &no).await;
    let runs = stub.requests().len();
    let changed = json!([{
        "interruptId": "call_a",
        "status": "resolved",
        "payload": {"approved": false, "editedArgs": "not an object"},
    }]);
    let end = answered(&agent, "thread-weather", &changed).await;

    assert_eq!(end["code"], "APPROVAL_RESUME_INVALID_RESPONSE");
    assert_eq!(stub.requests().len(), runs);
}

#[tokio::test]
async fn test_terminal_rejection_retry_does_not_project_a_live_tool_result() {
    let (agent, _) = asked(&WEATHER[..1]);
    let no = json!({"approved": false});
    let input = answer_in("thread-weather", &"call_a".into(), &no);
    for _ in 0..2 {
        let events = play(&agent, &input).await;
        assert_eq!(of_type(&events, "RUN_ERROR"), json!([]));
        assert_eq!(of_type(&events, "TOOL_CALL_RESULT"), json!([]));
        assert_eq!(last(&events)["type"], "RUN_FINISHED");
    }
}

#[tokio::test]
async fn test_run_settles_server_collected_rejection_in_lifecycle() {
    let thread = "thread-server-rejection";
    let (agent, _) = asked(&[(thread, "approval_rejected", "Seattle")]);
    let store = agent.approvals();
    let no =
        agent_framework_ag_ui::Decision::new("approval_rejected", false, r#"{"city":"Seattle"}"#);
    decide(store, thread, &[no]).unwrap();
    let response = json!({
        "type": "function_approval_response",
        "id": "approval_rejected",
        "approved": false,
        "function_call": call("get_weather", "approval_rejected", json!({"city": "Seattle"})),
    });
    let record = json!({"collected_approval_responses": [response]});
    store.save_session(&at(thread), object(&record)).unwrap();

    let events = play(&agent, &user_in(thread, "Continue")).await;

    assert_eq!(of_type(&events, "RUN_ERROR"), json!([]));
    let status = status_of(&agent, thread, "approval_rejected");
    assert_eq!(status, ApprovalStatus::Rejected);
    let waiting = agent.approvals().waiting(&at(thread), false);
    assert_eq!(waiting, Vec::<String>::new());
}

#[tokio::test]
async fn test_canonical_hosted_approval_resume_rejects_edited_arguments_without_mutating_pending() {
    let agent = AgUiAgent::new(Stub::new(&json!([])));
    let thread = "thread-hosted";
    let mut question = NewApproval::new(
        ApprovalOwner::Hosted,
        at(thread),
        "mcpr_docs",
        "mcpr_docs",
        "docs_search",
        r#"{"query":"azure"}"#,
    );
    question.server_label = Some("Microsoft_Learn_MCP".into());
    agent.approvals().ask(question).unwrap();
    let answers = json!([{
        "interruptId": "mcpr_docs",
        "status": "resolved",
        "payload": {"accepted": true, "query": "untrusted edit"},
    }]);
    let end = answered(&agent, thread, &answers).await;

    assert_eq!(end["code"], "APPROVAL_RESUME_INVALID_RESPONSE");
    let open = agent
        .approvals()
        .find_open(&at(thread), "mcpr_docs")
        .unwrap();
    assert_eq!(open.status, ApprovalStatus::Pending);
    assert_eq!(open.question.arguments, r#"{"query":"azure"}"#);
}

#[tokio::test]
async fn test_approval_lifecycle_scans_exact_thread_keys_with_colons() {
    let (agent, _) = asked(&[("tenant:thread", "call_1", "Seattle")]);

    let other = last(&play(&agent, &user_in("tenant", "Hi")).await);
    assert_eq!(other["type"], "RUN_FINISHED");
    let same = last(&play(&agent, &user_in("tenant:thread", "Hi")).await);
    assert_eq!(same["code"], "APPROVAL_RESUME_REQUIRED");
}

#[test]
fn test_extract_resume_payload_prefers_top_level_resume() {
    let resume = json!({"interrupts": [{"id": "req_1", "value": "approved"}]});
    let props = json!({"command": {"resume": "ignored"}});
    assert_eq!(find_resume(Some(&resume), Some(&props)), Some(resume));
}

#[test]
fn test_extract_resume_payload_reads_forwarded_command_resume() {
    let answer =
        r#"{"airline":"KLM","departure":"Amsterdam (AMS)","arrival":"San Francisco (SFO)"}"#;
    let props = json!({"command": {"resume": answer}});
    let found = find_resume(None, Some(&props)).unwrap();
    assert!(found.as_str().unwrap().contains("KLM"));
}
