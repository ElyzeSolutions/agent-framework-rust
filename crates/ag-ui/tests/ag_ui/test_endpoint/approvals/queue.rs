//! An agent that shows one question after the other, and keeps the answers until each question has one.

use std::sync::Arc;

use agent_framework_ag_ui::{ApprovalStore, MemorySnapshots};
use agent_framework_core::MiddlewareSet;
use agent_framework_core::types::{JsonMap, Role};
use agent_framework_harness::ToolApproval;

use super::*;

/// An agent with this middleware for approvals.
fn asks_one_by_one(client: &FakeClient, tools: Vec<Tool>, approval: ToolApproval) -> ChatAgent {
    let agent = ChatAgent::builder(client.clone())
        .name("test_agent")
        .instructions("Test")
        .tools(tools)
        .middleware(MiddlewareSet::new().with_agent(approval));
    agent.build().expect("an agent")
}

/// `_build_tool_approval_queue_endpoint`
fn queue() -> (ChatAgent, FakeClient, Ran) {
    let ran = Ran::new();
    let tools = vec![
        ran.guarded("first_tool", &[], "first result"),
        ran.guarded("second_tool", &[], "second result"),
    ];
    let both = json!([
        call("first_tool", "call_first", "{}"),
        call("second_tool", "call_second", "{}"),
    ]);
    let client = FakeClient::new([reply(&[both]), says("Done."), says("Done.")]);
    let agent = asks_one_by_one(&client, tools, ToolApproval::new());
    (agent, client, ran)
}

/// The id of the only question, which is about this call.
fn the_question(questions: &Value, call_id: &str) -> Value {
    assert_eq!(each(questions, "toolCallId"), json!([call_id]));
    let id = questions[0]["id"].clone();
    assert!(text(&id).starts_with("af-call-"), "{id}");
    id
}

/// `[content.call_id for content in replayed_results]`
fn results_for_model(client: &FakeClient) -> Value {
    let contents = contents_in(&model_messages(client));
    let results = items(&contents).filter(|content| content["type"] == "function_result");
    results.map(|result| result["call_id"].clone()).collect()
}

#[tokio::test]
async fn test_endpoint_agent_approval_resume_surfaces_queued_tool_approval() {
    let (agent, client, ran) = queue();
    let talk = Talk::new(
        AgUiAgent::with_options(agent, unconfirmed()),
        "thread-queued-approval",
    );
    let first = the_question(&talk.ask("Run both tools").await, "call_first");
    assert_eq!(ran.all(), [""; 0]);

    let events = talk.resume(&[agree(first)]).await;
    assert_eq!(results_in(&events), json!([]));
    let second = the_question(&interrupts_in(&events), "call_second");
    let ends = each(&of_type(&events, "TOOL_CALL_END"), "toolCallId");
    assert!(!has(&ends, "call_first"));
    assert_eq!(ran.all(), [""; 0]);
    assert_eq!(client.calls(), 1);

    let events = talk.resume(&[agree(second)]).await;
    assert_eq!(
        results_in(&events),
        json!([
            ["call_first", "first result"],
            ["call_second", "second result"]
        ])
    );
    assert_eq!(ran.all(), ["first_tool", "second_tool"]);
    assert_eq!(
        results_for_model(&client),
        json!(["call_first", "call_second"])
    );
}

/// The ids of the calls whose results are in these messages.
fn results_kept(messages: &Value) -> Value {
    let results = items(messages).filter(|message| message["role"] == "tool");
    results.map(call_id_of).collect()
}

fn call_id_of(message: &Value) -> Value {
    let id = message.get("toolCallId").or(message.get("tool_call_id"));
    id.cloned().unwrap_or_default()
}

#[tokio::test]
async fn test_endpoint_queued_approval_snapshot_retains_every_released_result() {
    let store = Arc::new(MemorySnapshots::new());
    let (agent, client, ran) = queue();
    let options = unconfirmed().snapshots(Arc::<MemorySnapshots>::clone(&store));
    let thread = "thread-queued-snapshot";
    let talk = Talk::scoped(AgUiAgent::with_options(agent, options), thread);
    let first = talk.ask("Run both tools").await[0]["id"].clone();
    let events = talk.resume(&[agree(first)]).await;
    no_error(&events);
    let second = interrupts_in(&events)[0]["id"].clone();
    let events = talk.resume(&[agree(second)]).await;
    no_error(&events);
    assert_eq!(ran.all(), ["first_tool", "second_tool"]);

    let messages = messages_in(&events);
    let both = json!(["call_first", "call_second"]);
    assert_eq!(results_kept(&messages), both);
    // Both results follow the message with the calls, and the answer of the model comes after them.
    assert_eq!(
        each(&messages, "role"),
        json!(["user", "assistant", "tool", "tool", "assistant"]),
        "{messages}"
    );
    let saved = kept(&*store, "tenant-a", thread).await;
    assert_eq!(results_kept(&saved["messages"]), both);

    no_error(&talk.say("What happened?").await);
    assert_eq!(results_for_model(&client), both);
}

/// `[(role, text)]`, with the ids of the calls and the results.
fn transcript(messages: &Value) -> Value {
    let line = |message: &Value| {
        let calls = message.get("toolCalls").or(message.get("tool_calls"));
        match (message["role"].as_str(), calls) {
            (Some("tool"), _) => {
                let result = text(&message["content"]);
                json!(["tool", format!("{}={result}", text(&call_id_of(message)))])
            }
            (_, Some(calls)) => json!(["call", calls[0]["id"]]),
            (role, None) => json!([role, message["content"]]),
        }
    };
    items(messages).map(line).collect()
}

/// `(type, id of the call, result)` of the calls and results that the model reads.
fn pairs(client: &FakeClient) -> Value {
    let contents = contents_in(&model_messages(client));
    let line = |content: &Value| match content["type"].as_str() {
        Some(kind @ "function_call") => Some(json!([kind, content["call_id"], null])),
        Some(kind @ "function_result") => {
            Some(json!([kind, content["call_id"], content["result"]]))
        }
        _ => None,
    };
    items(&contents).filter_map(line).collect()
}

#[tokio::test]
async fn test_endpoint_approval_snapshot_pairs_result_with_later_turn_reusing_call_id() {
    let store = Arc::new(MemorySnapshots::new());
    let ran = Ran::new();
    let log = ran.clone();
    let lookup = agent_framework_testkit::tool("lookup", &[], move |_: &JsonMap| {
        log.log("lookup");
        format!("result {}", log.all().len())
    });
    let client = FakeClient::new([
        calls("lookup", "call_reused", "{}"),
        says("Done 1."),
        calls("lookup", "call_reused", "{}"),
        says("Done 2."),
        calls("lookup", "call_reused", "{}"),
    ]);
    let tools = vec![lookup.needs_approval()];
    let agent = asks_one_by_one(&client, tools, ToolApproval::new());
    let options = unconfirmed().snapshots(Arc::<MemorySnapshots>::clone(&store));
    let thread = "thread-reused-call-id-across-turns";
    let talk = Talk::scoped(AgUiAgent::with_options(agent, options), thread);
    let mut events = Value::Null;
    for turn in ["First", "Second"] {
        let id = talk.ask(turn).await[0]["id"].clone();
        events = talk.resume(&[agree(id)]).await;
        no_error(&events);
    }
    assert_eq!(ran.all().len(), 2);

    let expected = json!([
        ["user", "First"],
        ["call", "call_reused"],
        ["tool", "call_reused=result 1"],
        ["assistant", "Done 1."],
        ["user", "Second"],
        ["call", "call_reused"],
        ["tool", "call_reused=result 2"],
        ["assistant", "Done 2."],
    ]);
    assert_eq!(transcript(&messages_in(&events)), expected);
    let saved = kept(&*store, "tenant-a", thread).await;
    assert_eq!(transcript(&saved["messages"]), expected);

    no_error(&talk.say("Third").await);
    assert_eq!(
        pairs(&client),
        json!([
            ["function_call", "call_reused", null],
            ["function_result", "call_reused", "result 1"],
            ["function_call", "call_reused", null],
            ["function_result", "call_reused", "result 2"],
        ])
    );
}

#[tokio::test]
async fn test_endpoint_skips_abandoned_later_call_reusing_settled_approval_call_id() {
    let ran = Ran::new();
    let client = FakeClient::new([
        calls("lookup", "call_reused", "{}"),
        says("Done."),
        calls("pick_color", "call_reused", "{}"),
        says("Done."),
    ]);
    let tools = vec![ran.guarded("lookup", &[], "result 1")];
    let agent = asks_one_by_one(&client, tools, ToolApproval::new());
    let options = unconfirmed().snapshots(MemorySnapshots::new());
    let agent = AgUiAgent::with_options(agent, options);
    let thread = "thread-reused-call-id-abandoned";
    let talk = Talk::scoped(agent.clone(), thread);
    let pick = json!([{"name": "pick_color", "description": "Pick a color", "parameters": {"type": "object"}}]);
    let say = async |fields: Value| {
        let events = talk.send(&joined(&[fields, json!({"tools": pick})])).await;
        no_error(&events);
        events
    };
    let id = interrupts_in(&say(user("First")).await)[0]["id"].clone();
    say(json!({"messages": [], "resume": [agree(id)]})).await;
    assert_eq!(ran.all(), ["lookup"]);

    // The approval that is over stays in the store for a repeated answer, and the next turn uses the id of its call again.
    let known = agent
        .approvals()
        .of_thread(&at(&format!("tenant-a/{thread}")));
    assert_eq!(known.len(), 1);
    assert_eq!(known[0].question.call_id, "call_reused");
    assert!(known[0].status.is_over());

    say(user("Second")).await;
    // The person never answers the call of the client and goes on.
    say(user("Never mind")).await;
    let pairs = pairs(&client);
    let (call, result) = ("function_call", "function_result");
    assert_eq!(each_at(&pairs, 0), json!([call, result, call, result]));
    assert_eq!(each_at(&pairs, 1), json!(vec!["call_reused"; 4]));
    assert_eq!(pairs[1][2], "result 1");
    assert!(has(text(&pairs[3][2]), "Tool execution skipped"));
}

/// A yes that waits for the others does not live longer than its question.
#[tokio::test]
async fn test_endpoint_collected_approval_preserves_original_expiration() {
    for (retry_time, is_in_time) in [(25, true), (33, false)] {
        let (agent, _, ran) = queue();
        let store = ApprovalStore::new().pending_for(secs(30)).unwrap();
        let (store, clock) = with_clock(store.finished_for(secs(1)).unwrap());
        let agent = AgUiAgent::with_approvals(Arc::new(agent), unconfirmed(), Arc::new(store));
        let talk = Talk::new(agent, "queue-expiration");
        let first = talk.ask("Act").await[0]["id"].clone();
        clock.advance(secs(20));
        let second = interrupts_in(&talk.resume(&[agree(first)]).await)[0]["id"].clone();
        assert_eq!(ran.all(), [""; 0]);
        clock.advance(secs(retry_time - 20));
        let events = talk.resume(&[agree(second)]).await;
        if is_in_time {
            no_error(&events);
            assert_eq!(ran.all(), ["first_tool", "second_tool"]);
        } else {
            has_type(&events, "RUN_ERROR");
            assert_eq!(ran.all(), [""; 0]);
        }
    }
}

/// The next turn after a closed question: the model reads only the new message, and nobody is asked.
async fn check_fresh(talk: &Talk, client: &FakeClient, ran: &Ran) {
    assert_eq!(client.calls(), 1);
    let events = talk.say("Fresh request").await;
    is_over(&events);
    let starts = each(&of_type(&events, "TOOL_CALL_START"), "toolCallId");
    assert!(!has(&starts, "call_second"));
    assert_eq!(ran.all(), [""; 0]);
    let requests = client.requests();
    let messages = requests.last().unwrap().messages.visible();
    let own = messages.filter(|message| message.role != Role::SYSTEM);
    let read: Value = own.map(|it| json!([it.role.as_str(), it.text()])).collect();
    assert_eq!(read, json!([["user", "Fresh request"]]));
}

#[tokio::test]
async fn test_endpoint_agent_approval_cancel_discards_queued_tool_approval() {
    let (agent, client, ran) = queue();
    let talk = Talk::new(
        AgUiAgent::with_options(agent, unconfirmed()),
        "thread-queued-cancel",
    );
    let first = the_question(&talk.ask("Run both tools").await, "call_first");
    let events = talk.resume(&[cancel(first)]).await;
    exactly(&events, &["RUN_STARTED", "RUN_FINISHED"]);
    check_fresh(&talk, &client, &ran).await;
}

#[tokio::test]
async fn test_endpoint_agent_approval_cancel_clears_queued_state_when_visible_entry_evicted() {
    let (agent, client, ran) = queue();
    let agent: Arc<dyn agent_framework_core::Agent> = Arc::new(agent);
    let thread = "thread-queued-cancel-evicted";
    let open = || {
        let store = Arc::new(ApprovalStore::new());
        AgUiAgent::with_approvals(Arc::clone(&agent), unconfirmed(), store)
    };
    let before = open();
    let talk = Talk::new(before.clone(), thread);
    let first = the_question(&talk.ask("Run both tools").await, "call_first");
    let place = at(&format!("{SCOPE}/{thread}"));
    let kept = json!(before.approvals().session(&place));
    assert!(kept.to_string().contains("call_second"), "{kept}");

    // The server lost its memory.
    let talk = Talk::new(open(), thread);
    let events = talk.resume(&[cancel(first)]).await;
    assert_eq!(codes(&events), json!(["APPROVAL_RESUME_NOT_FOUND"]));
    check_fresh(&talk, &client, &ran).await;
}

#[tokio::test]
async fn test_endpoint_agent_approval_resume_processes_collected_auto_approved_response() {
    let ran = Ran::new();
    let tools = vec![
        ran.guarded("auto_tool", &[], "auto result"),
        ran.guarded("manual_tool", &[], "manual result"),
    ];
    let both = json!([
        call("auto_tool", "call_auto", "{}"),
        call("manual_tool", "call_manual", "{}"),
    ]);
    let client = FakeClient::new([reply(&[both]), says("Done.")]);
    let rule = ToolApproval::new().approve_if(|call| call.name == "auto_tool");
    let agent = asks_one_by_one(&client, tools, rule);
    let talk = Talk::new(
        AgUiAgent::with_options(agent, unconfirmed()),
        "thread-auto-approval",
    );
    let id = the_question(&talk.ask("Run both tools").await, "call_manual");
    assert_eq!(ran.all(), [""; 0]);

    let events = talk.resume(&[agree(id)]).await;
    assert_eq!(
        results_in(&events),
        json!([
            ["call_auto", "auto result"],
            ["call_manual", "manual result"]
        ])
    );
    assert_eq!(ran.all(), ["auto_tool", "manual_tool"]);
    let results = results_for_model(&client);
    assert_eq!(set(&results), set(&json!(["call_manual", "call_auto"])));
}
