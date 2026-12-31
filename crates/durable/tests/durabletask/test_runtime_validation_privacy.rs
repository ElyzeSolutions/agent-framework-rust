//! An answer in a wrong form: the turn fails, nobody sees the text of the model, and all that happened before stays.

use std::sync::Arc;

use agent_framework_agent::SessionHistory;
use agent_framework_core::{ClientInfo, History};
use agent_framework_durable::{DurableClient, DurableRunRequest, MemoryHub, Tasks, Worker};
use agent_framework_testkit::{FakeClient, Logs, Reply, in_time, say, tool};
use serde_json::{Value, json};

use crate::host::{Host, chat};
use crate::service::{builder, codes, durable, kept, saved_session};
use crate::test_invocation_safety::call_lookup;

const PRIVATE: &str = "SYNTHETIC_PRIVATE_4711";

fn wants_number() -> Value {
    json!({
        "__response_schema_type__": "json_schema",
        "name": "answer",
        "schema": {
            "type": "object",
            "properties": {"answer": {"type": "integer"}},
            "required": ["answer"],
        },
    })
}

/// This is no JSON, so it has no form at all.
fn wrong_answer() -> String {
    format!("{{\"answer\": {PRIVATE}")
}

fn request(turn: &str) -> Value {
    json!({"message": "public question", "correlationId": turn, "response_format": wants_number()})
}

#[tokio::test]
async fn test_registered_durabletask_host_commits_safe_failure_and_suppresses_cold_duplicate() {
    let logs = Logs::start();
    let model = FakeClient::new([say(wrong_answer())]);
    let hub = MemoryHub::new();
    let start = || {
        let mut tasks = Tasks::new();
        chat(&model).register(&mut tasks).unwrap();
        Worker::default()
            .start_in_memory(&hub, Arc::new(tasks))
            .unwrap()
    };
    let client = DurableClient::new(hub.clone());
    let agent = client.agent("review").unwrap();
    let request = DurableRunRequest::from_json(request("private")).unwrap();
    let session = agent.create_session();
    let mut answers = Vec::new();
    for _ in 0..2 {
        let _worker = start();
        let run = agent.start(&request, Some(&session)).await.unwrap();
        let answer = in_time(run.answer()).await.response;
        assert_eq!(codes(&answer), ["InvalidValue"]);
        assert!(!answer.text().contains(PRIVATE));
        answers.push(json!(answer));
    }
    assert_eq!(answers[0], answers[1]);
    assert_eq!(model.calls(), 1);
    assert!(logs.texts().iter().all(|line| !line.contains(PRIVATE)));
}

#[tokio::test]
async fn test_serialization_failure_preserves_tool_progress_prior_history_and_session() {
    for (stores, is_per_call) in [(false, false), (false, true), (true, false), (true, true)] {
        let lookup = tool("lookup", &["key"], |_| "value:durable".to_owned());
        let conversation = stores.then_some("service-thread");
        let last = if stores {
            kept(&wrong_answer(), "service-thread")
        } else {
            say(wrong_answer())
        };
        let client = FakeClient::new([say("prior answer"), call_lookup(conversation), last]);
        let client = client.with_info(ClientInfo {
            stores_by_default: false,
            ..ClientInfo::default()
        });
        let agent = builder(&client)
            .tools(vec![lookup.clone()])
            .provider(History::new(SessionHistory::new()))
            .save_each_call(is_per_call);
        let mut host = Host::new(durable(agent));
        host.say("prior turn", "prior").await;
        let before = host.raw();

        let mut request = request("private");
        request["options"] = json!({"store": stores});
        let failed = host.run(request.clone()).await;
        assert_eq!(codes(&failed), ["InvalidValue"]);
        assert!(!json!(failed).to_string().contains(PRIVATE));
        assert_eq!((lookup.call_count(), client.calls()), (1, 3));
        let raw = host.raw();
        let results = &raw["data"]["terminalResults"];
        assert!(!results.to_string().contains(PRIVATE));
        assert_eq!(results["prior"], before["data"]["terminalResults"]["prior"]);
        let history = raw["data"]["conversationHistory"].as_array().unwrap();
        let old = before["data"]["conversationHistory"].as_array().unwrap();
        assert_eq!(history[..old.len()], old[..]);
        if stores {
            assert_eq!(saved_session(&host)["service_session_id"], "service-thread");
        } else {
            let new = json!(history[old.len()..]).to_string();
            assert!(new.contains("value:durable"), "{new}");
        }
        let again = host.run(request).await;
        assert_eq!(json!(again), json!(failed));
        assert_eq!((lookup.call_count(), client.calls()), (1, 3));
    }
}

#[tokio::test]
async fn test_safe_failure_commit_retains_existing_rollback_and_uncertain_ack_rules() {
    for is_taken in [false, true] {
        let client = FakeClient::new([say(wrong_answer()), say(wrong_answer())].map(Reply::from));
        let mut host = Host::new(chat(&client));
        let before = host.saved.clone();
        host.run(request("private")).await;
        // The worker does not know whether the scheduler took the state.
        if !is_taken {
            host.saved = before;
        }
        host.agent = chat(&client);
        let answer = host.run(request("private")).await;
        assert_eq!(codes(&answer), ["InvalidValue"]);
        let calls = if is_taken { 1 } else { 2 };
        assert_eq!(client.calls(), calls);
        let again = host.run(request("private")).await;
        assert_eq!(json!(again), json!(answer));
        assert_eq!(client.calls(), calls);
    }
}

#[tokio::test]
async fn test_real_openai_validation_cause_is_sanitized_before_durable_delivery() {
    // JSON, but not in the wanted form.
    let logs = Logs::start();
    let text = json!({"answer": PRIVATE}).to_string();
    let client = FakeClient::new([say(text)]);
    let mut host = Host::new(chat(&client));
    let answer = host.call("run", Some(request("private"))).await.unwrap();
    let answer = answer.unwrap();
    // Nobody checks the schema of a program in another language here. The caller reads the value into its own type.
    assert_eq!(answer["value"], json!({"answer": PRIVATE}));
    assert!(logs.texts().iter().all(|line| !line.contains(PRIVATE)));
}
