//! One answer of the model with several calls. Only some of them need a person.

use agent_framework_ag_ui::{AgUiOptions, ApprovalStatus, MemorySnapshots};

use super::*;

/// `_build_mixed_approval_batch_endpoint`: `sensitive_action` waits, and `lookup_weather` with it.
struct Mixed {
    talk: Talk,
    ran: Ran,
    client: FakeClient,
    agent: Changing,
    tools: Vec<Tool>,
    /// The id of the question.
    id: Value,
}

async fn mixed(thread: &'static str) -> Mixed {
    let ran = Ran::new();
    let tools = vec![
        ran.guarded("sensitive_action", &["city"], "Sensitive action in"),
        ran.free("lookup_weather", &["city"], "Weather in"),
    ];
    let city = || json!({"city": "Seattle"});
    let both = json!([
        call("sensitive_action", "call_sensitive", city()),
        call("lookup_weather", "call_weather", city()),
    ]);
    let client = FakeClient::new([reply(&[both]), says("Done.")]);
    let agent = Changing::new(chat_agent(&client, tools.clone()));
    let options = AgUiOptions::new().snapshots(MemorySnapshots::new());
    let talk = Talk::scoped(AgUiAgent::with_options(agent.clone(), options), thread);
    let events = talk.say("Run both tools").await;
    assert_eq!(results_in(&events), json!([]));
    let questions = interrupts_in(&events);
    assert_eq!(len(&questions), 1);
    let id = questions[0]["id"].clone();
    assert!(text(&id).starts_with("af-call-"));
    assert_eq!(questions[0]["toolCallId"], "call_sensitive");
    Mixed {
        talk,
        ran,
        client,
        agent,
        tools,
        id,
    }
}

fn both_results() -> Value {
    json!([
        ["call_sensitive", "Sensitive action in Seattle"],
        ["call_weather", "Weather in Seattle"],
    ])
}

const BOTH: [&str; 2] = ["sensitive_action:Seattle", "lookup_weather:Seattle"];

/// `[(call_id, result)]` that the model got with the last request.
fn model_results(client: &FakeClient) -> Value {
    let results = of_type(&contents_in(&model_messages(client)), "function_result");
    let result = |content: &Value| json!([content["call_id"], content["result"]]);
    items(&results).map(result).collect()
}

#[tokio::test]
async fn test_endpoint_agent_approval_resume_releases_already_approved_sibling() {
    let it = mixed("thread-mixed-batch").await;
    let events = it.talk.resume(&[agree(it.id)]).await;
    assert_eq!(results_in(&events), both_results());
    assert_eq!(it.ran.all(), BOTH);
    let started = each(&of_type(&events, "TOOL_CALL_START"), "toolCallId");
    assert!(!has(&started, "call_weather"));
    assert_eq!(model_results(&it.client), both_results());
}

#[tokio::test]
async fn test_endpoint_agent_disabled_resume_releases_all_unstarted_local_grants() {
    let it = mixed("thread-disabled-mixed-grants").await;
    it.agent.set(without_calls(&it.client, it.tools.clone()));
    let events = it.talk.resume(&[agree(it.id.clone())]).await;
    assert_eq!(codes(&events), json!(["APPROVAL_INVOCATION_DISABLED"]));
    assert_eq!(results_in(&events), json!([]));
    assert_eq!(it.ran.all(), [""; 0]);

    it.agent.set(chat_agent(&it.client, it.tools));
    let events = it.talk.resume(&[agree(it.id)]).await;
    no_error(&events);
    assert_eq!(results_in(&events), both_results());
    assert_eq!(it.ran.all(), BOTH);
}

#[tokio::test]
async fn test_endpoint_agent_approval_resume_persists_replayable_tool_results() {
    let it = mixed("thread-mixed-replay").await;
    let events = it.talk.resume(&[agree(it.id)]).await;
    assert_eq!(results_in(&events), both_results());
    assert_eq!(it.ran.all(), BOTH);

    let events = it.talk.send(&json!({"messages": []})).await;
    let messages = messages_in(&events);
    let results = items(&messages).filter(|message| message["role"] == "tool");
    let results: Value = results
        .map(|message| json!([message["toolCallId"], message["content"]]))
        .collect();
    assert_eq!(results, both_results());
    assert!(!items(&messages).any(|message| is_filled(&message["function_approvals"])));
    assert!(!messages.to_string().contains("Tool execution skipped"));

    it.talk.say("Continue").await;
    assert_eq!(model_results(&it.client), both_results());
}

#[tokio::test]
async fn test_endpoint_agent_approval_rejection_releases_already_approved_sibling() {
    let it = mixed("thread-mixed-reject").await;
    let events = it.talk.resume(&[disagree(it.id)]).await;
    assert_eq!(
        results_in(&events),
        json!([["call_weather", "Weather in Seattle"]])
    );
    assert_eq!(it.ran.all(), ["lookup_weather:Seattle"]);
    let refused = "Error: Tool call invocation was rejected by user.";
    assert_eq!(
        model_results(&it.client),
        json!([
            ["call_sensitive", refused],
            ["call_weather", "Weather in Seattle"]
        ])
    );
}

#[tokio::test]
async fn test_endpoint_agent_approval_cancellation_does_not_release_already_approved_sibling() {
    let it = mixed("thread-mixed-cancel").await;
    let events = it.talk.resume(&[cancel(it.id)]).await;
    exactly(&events, &["RUN_STARTED", "RUN_FINISHED"]);
    assert_eq!(it.ran.all(), [""; 0]);
    assert_eq!(it.client.calls(), 1);
}

#[tokio::test]
async fn test_endpoint_agent_mixed_retry_reprojects_completed_sibling_without_reexecution() {
    let ran = Ran::new();
    let record = ran.free("record_city", &["city"], "Recorded");
    let agent = screen(&FakeClient::new([says("Done.")]), record);
    let thread = "thread-completed-sibling";
    let (seattle, portland) = (r#"{"city":"Seattle"}"#, r#"{"city":"Portland"}"#);
    let of = |name: &'static str| (format!("approval-{name}"), format!("call-{name}"));
    let (id, call_id) = of("seattle");
    let first = asked(&agent, thread, (&id, &call_id, "record_city", seattle));
    let place = format!("{SCOPE}/{thread}");
    let store = agent.approvals();
    let mut decision = yes("seattle", seattle);
    decision.name = Some("record_city".into());
    decision.original_arguments = Some(seattle.into());
    let permit = claim(store, &place, decision);
    done(store, &permit, &call_id, "Recorded Seattle");
    assert_eq!(status(store, first), ApprovalStatus::Settled);
    let (id, call_id) = of("portland");
    asked(&agent, thread, (&id, &call_id, "record_city", portland));

    let talk = Talk::new(agent, thread);
    let answers = [agree("approval-seattle"), agree("approval-portland")];
    let events = talk.resume(&answers).await;
    no_error(&events);
    assert_eq!(
        results_in(&events),
        json!([
            ["call-seattle", "Recorded Seattle"],
            ["call-portland", "Recorded Portland"]
        ])
    );
    assert_eq!(ran.all(), ["record_city:Portland"]);
}

#[tokio::test]
async fn test_endpoint_retained_and_pending_occurrences_resume_independently() {
    for is_same_id in [true, false] {
        let ran = Ran::new();
        let of = |name: &str| {
            let provider = format!("provider-{name}");
            let call_id = if is_same_id { "shared" } else { &provider };
            reply(&[json!([call_with_id(
                name,
                "record",
                call_id,
                json!({"value": name})
            )])])
        };
        let client = FakeClient::new([of("first"), says("Done."), of("second"), says("Done.")]);
        let agent = screen(&client, ran.guarded("record", &["value"], "Recorded"));
        let talk = Talk::new(agent, "retained-occurrences");
        for id in ["first", "second"] {
            let questions = talk.ask(&format!("Record {id}")).await;
            assert_eq!(each(&questions, "id"), json!([id]));
            if id == "first" {
                no_error(&talk.resume(&[agree("first")]).await);
                assert_eq!(ran.all(), ["record:first"]);
            }
        }
        for _ in 0..2 {
            let events = talk.resume(&[agree("first"), agree("second")]).await;
            no_error(&events);
            assert_eq!(ran.all(), ["record:first", "record:second"]);
            let results = each_at(&results_in(&events), 1);
            assert_eq!(results, json!(["Recorded first", "Recorded second"]));
        }
    }
}
