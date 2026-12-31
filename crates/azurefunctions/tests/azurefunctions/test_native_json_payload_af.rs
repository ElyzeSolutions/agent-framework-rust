use std::sync::{Arc, Mutex};

use agent_framework_azurefunctions::AppSettings;
use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_core::{Agent, AgentInfo, AgentStream, ChatOptions, RunRequest};
use agent_framework_durable::backend::RunPhase;
use agent_framework_durable::durabletask::EntityId;
use agent_framework_durable::durabletask::task_registry::Orchestration;
use agent_framework_durable::{AgentSessionId, HistoryMode};
use agent_framework_workflows::{DataType, WorkflowData};
use chrono::{TimeDelta, Utc};
use serde_json::{Value, json};

use crate::host::{Echo, Host, app_with, outcome};
use crate::replay::{Replay, asked, end};
use crate::stage::{Notes, Stage, asking, echo, echoing, inside, single, stage, state};

const EMPTY: &str = r#"{"schemaVersion":"2.0.0","data":{"conversationHistory":[],"terminalResults":{},"completionReceipts":{}}}"#;

fn host() -> Host {
    // The agent has no memory of its own, so the entity gives it the conversation.
    let settings = AppSettings {
        configure: Some(Arc::new(|agent| agent.with_history(HistoryMode::Replay))),
        ..AppSettings::default()
    };
    Host::new(app_with(settings, [Echo::named("json-agent")]))
}

fn entity() -> EntityId {
    AgentSessionId::new("json-agent", "key").entity().unwrap()
}

/// A value in which Python would see one of its own classes.
fn envelope() -> Value {
    json!({"__class__": "_Probe", "__module__": "tests", "__data__": {"value": 7}})
}

/// An operation without an input does not look at one that a caller gives.
#[tokio::test]
async fn test_agent_entity_untagged_operation_input_stays_plain_json() {
    for operation in ["reset", "expire_responses", "missing", "delete"] {
        let batch = host()
            .operation(&entity(), operation, Some(&envelope()), None)
            .await;

        let is_known = operation != "missing";
        assert_eq!(outcome(&batch).is_ok(), is_known, "{operation}");
        let state = batch.entity_state.unwrap_or_default();
        assert!(!state.contains("_Probe") && !state.contains("__class__"));
    }
}

#[tokio::test]
async fn test_generated_agent_rejects_unsupported_operations_without_state_changes() {
    for operation in [
        "set_state",
        "_set_state_dict",
        "get_state",
        "_get_state_dict",
        "persist_state",
        "_initialize_entity_context",
        "signal_entity",
        "schedule_new_orchestration",
        "__init__",
        "__class__",
        "run_agent",
    ] {
        let batch = host()
            .operation(&entity(), operation, Some(&envelope()), Some(EMPTY))
            .await;

        assert!(outcome(&batch).is_err(), "{operation}");
        assert_eq!(batch.entity_state.as_deref(), Some(EMPTY));
    }
}

#[tokio::test]
async fn test_generated_agent_maintenance_results_and_delete_contract() {
    let (host, entity) = (host(), entity());
    let mut state: Option<String> = None;
    for id in ["expired", "live"] {
        let request = json!({"message": "go", "correlationId": id});
        let batch = host
            .operation(&entity, "run", Some(&request), state.as_deref())
            .await;
        outcome(&batch).unwrap();
        state = batch.entity_state;
    }
    let mut raw: Value = serde_json::from_str(&state.unwrap()).unwrap();
    let now = Utc::now();
    let days_ago = |days| (now - TimeDelta::days(days)).to_rfc3339();
    for field in ["terminalResults", "completionReceipts"] {
        let record = &mut raw["data"][field]["expired"];
        record["completedAt"] = days_ago(2).into();
        record["resultExpiresAt"] = days_ago(1).into();
    }
    let raw = raw.to_string();
    let data =
        |state: &str| -> Value { serde_json::from_str::<Value>(state).unwrap()["data"].take() };
    let call = async |operation: &str, state: &str| {
        let batch = host.operation(&entity, operation, None, Some(state)).await;
        (outcome(&batch).unwrap(), batch.entity_state)
    };

    let (count, state) = call("expire_responses", &raw).await;
    assert_eq!(count, 1);
    let (count, state) = call("expire_responses", &state.unwrap()).await;
    assert_eq!(count, 0);
    let state = state.unwrap();
    let before = data(&state);
    assert_ne!(before["conversationHistory"], json!([]));
    let receipt = &before["completionReceipts"]["expired"];
    assert_eq!(receipt["resultState"], "unavailable");

    let (result, state) = call("reset", &state).await;
    assert_eq!(result, Value::Null);
    let state = state.unwrap();
    let after = data(&state);
    assert_eq!(after["conversationHistory"], json!([]));
    assert!(after.get("session").is_none_or(Value::is_null));
    for field in ["terminalResults", "completionReceipts"] {
        assert_eq!(after[field], before[field]);
    }

    let (result, state) = call("delete", &state).await;
    assert_eq!(result, Value::Null);
    assert_eq!(state.unwrap_or_default(), "");
}

/// An agent whose answer has a value that a service gave.
struct Opaque {
    info: AgentInfo,
    value: Value,
    metadata: Arc<Mutex<Vec<Value>>>,
}

impl Agent for Opaque {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        self.metadata
            .lock()
            .unwrap()
            .push(json!(request.options.metadata));
        let mut message = Message::assistant("done");
        let properties = &mut message.additional_properties;
        properties.insert("opaque".to_owned(), self.value.clone());
        let answer = AgentResponse::new(vec![message]);
        AgentStream::generate(|_| async move { Ok(answer) })
    }
}

/// The way of a value: orchestration, entity, agent, state of the entity, orchestration.
#[tokio::test]
async fn test_get_agent_input_result_and_entity_state_keep_envelopes_as_data() {
    let value = json!({
        "keep": [null, false, 0, "雪"], "sdk": envelope(), "nested": [{"inner": envelope()}],
        "large": "x".repeat(300_000),
    });
    let metadata = Arc::<Mutex<Vec<Value>>>::default();
    let agent = Opaque {
        info: AgentInfo {
            name: Some("json-agent".into()),
            ..AgentInfo::default()
        },
        value: value.clone(),
        metadata: Arc::clone(&metadata),
    };
    let mut app = app_with(AppSettings::default(), [Arc::new(agent) as Arc<dyn Agent>]);
    let asks = app.orchestrated_agent("json-agent").unwrap();
    let code = move |context: &mut Orchestration<'_, '_>, input: Value| {
        let session = asks.create_session(context)?;
        let options = ChatOptions {
            metadata: input.as_object().cloned().unwrap_or_default(),
            ..ChatOptions::default()
        };
        let request = asks.request(context, &[Message::user("go")], options)?;
        let answer = asks.ask(context, &request, &session)?.response;
        Ok(answer.messages[0].additional_properties["opaque"].clone())
    };
    app.tasks().orchestration("invoke", "", [], code).unwrap();
    let host = Host::new(app);
    let mut run = Replay::new(host.app.clone(), "invoke");

    let (id, called) = asked(&run.start(&value).await);
    let target = called.target_instance_id.clone().unwrap();
    let entity: EntityId = target.parse().unwrap();
    let input = serde_json::from_str(called.input.as_deref().unwrap()).unwrap();
    let batch = host
        .operation(&entity, &called.operation, Some(&input), None)
        .await;

    let produced = outcome(&batch).unwrap();
    assert_eq!(*metadata.lock().unwrap(), std::slice::from_ref(&value));
    let first = &produced["messages"][0];
    assert_eq!(first["additional_properties"]["opaque"], value);
    // The same request again gets the saved answer, and the agent does not run.
    let state = batch.entity_state.as_deref();
    let again = host
        .operation(&entity, &called.operation, Some(&input), state)
        .await;
    assert_eq!(outcome(&again).unwrap(), produced);
    assert_eq!(metadata.lock().unwrap().len(), 1);

    assert_eq!(
        end(&run.completed(id, called, &produced).await),
        Ok(value.clone())
    );
    assert_eq!(end(&run.again().await), Ok(value));
}

/// Values that some program reads as more than data.
fn payload() -> Value {
    json!({
        "nested": [envelope(), {"__pickled__": "gASVAAAA", "__type__": "tests:_Probe"}],
        "zero": 0,
        "no": false,
        "nothing": null,
    })
}

#[tokio::test]
async fn test_generated_workflow_start_and_child_result_keep_envelopes_as_data() {
    for is_nested in [false, true] {
        let notes = Notes::default();
        let kept = notes.clone();
        let host = stage(move || {
            let leaf = single("json-leaf", &echo("echo", &kept));
            if is_nested {
                single("json-parent", &inside("child", &leaf))
            } else {
                leaf
            }
        });
        let name = if is_nested {
            "json-parent"
        } else {
            "json-leaf"
        };

        host.run_root(name, &payload()).await;

        assert_eq!(notes.all(), [payload()]);
        assert_eq!(host.log().steps.len(), 1);
        assert_eq!(host.outputs("root"), [payload()]);
        assert_eq!(host.root(name).await["output"], json!([payload()]));
        assert_eq!(host.cold("root").await.0, 1);
        assert_eq!(notes.all().len(), 1);
    }
}

/// The answer to a question comes as an event, also before the run asks.
#[tokio::test]
async fn test_framework_event_keeps_envelopes_as_data() {
    let values = [
        payload(),
        envelope(),
        json!([envelope()]),
        json!("{\"__class__\": \"_Probe\"}"),
        json!(""),
        json!(0),
        json!(false),
        Value::Null,
    ];
    for value in values {
        for is_early in [false, true] {
            let notes = Notes::default();
            let kept = notes.clone();
            let host = stage(move || asking("events", &DataType::Any, &kept));
            let input = json!({"_durable_workflow_version": 2, "input": "ready?"});
            host.begin("dafx-events", "root", None, &input).await;
            if !is_early {
                host.work().await;
            }
            host.events("root", &[("approval", value.to_string())])
                .await;
            assert_eq!(notes.all(), [Value::Null; 0]);
            host.work().await;

            assert_eq!(notes.all(), std::slice::from_ref(&value));
            assert_eq!(host.outputs("root"), std::slice::from_ref(&value));
            assert_eq!(host.cold("root").await.0, 1);
        }
    }
}

#[tokio::test]
async fn test_workflow_status_keeps_output_and_custom_status_envelopes_as_data() {
    let host = Stage::new(crate::stage::app_of(echoing("json")));
    let mut done = state("root", "dafx-json", RunPhase::Completed);
    let kind = serde_json::to_value(Value::data_type()).unwrap();
    done.output = Some(json!([{"type": kind, "value": payload()}]));
    done.status = Some(payload());
    host.show([done]);

    let body = host.root("json").await;

    assert_eq!(body["output"], json!([payload()]));
    assert_eq!(body["customStatus"], payload());
}
