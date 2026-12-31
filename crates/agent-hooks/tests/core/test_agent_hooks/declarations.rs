//! Hooks from a document.

use std::collections::BTreeSet;

use agent_framework_agent_hooks::sdk::declaration::DeclarationErrorClass;
use agent_framework_agent_hooks::sdk::{
    AgentContextBuilder, DeclarationError, EnforcementMode, HostDeclaration, HostRegistry,
    HostSurface, InterceptionEmitter,
};
use agent_framework_agent_hooks::{DeclaredHooks, HostSession};
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{AgentExt, MiddlewareSet};
use agent_framework_testkit::{FakeClient, Reply, in_time, say, update};
use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::guards::{Allow, FULL_TOOL_RUN, PLAIN_RUN, Records, deny, points};
use crate::runs::{Weather, agent, asks_weather, play, weather_agent};

pub const VERSION: &str = "agent-hooks-declaration/1.0";

/// A binding of the kind of this framework.
pub fn binding(id: &str) -> Value {
    json!({"id": id, "kind": "agent_framework.interceptor"})
}

/// A document with these bindings.
pub fn document(bindings: impl IntoIterator<Item = Value>) -> HostDeclaration {
    HostDeclaration::from_value(raw(bindings)).unwrap()
}

/// The same as JSON, for a test that changes it.
pub fn raw(bindings: impl IntoIterator<Item = Value>) -> Value {
    json!({
        "declaration": VERSION,
        "configuration": {"posture": {"tool_seam_host_error": "terminate"}},
        "bindings": bindings.into_iter().collect::<Vec<_>>(),
    })
}

/// The refusal of the contract in an error.
pub fn refusal(error: &Error) -> &DeclarationError {
    let refusal = error.downcast_ref();
    refusal.unwrap_or_else(|| panic!("no refusal: {error}"))
}

/// One hook with the name `allow`, and the records.
fn allowing(document: HostDeclaration) -> (MiddlewareSet, Records) {
    let records = Records::default();
    let hooks = DeclaredHooks::new(document).interceptor("allow", Allow::default());
    (
        hooks.record_sink(records.sink()).middleware().unwrap(),
        records,
    )
}

#[tokio::test]
async fn test_declaration_value_runs_one_enforced_session_per_run() {
    let (records, guard, weather) = (Records::default(), Allow::default(), Weather::new());
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let hooks = DeclaredHooks::new(document([binding("allow")]));
    let hooks = hooks.interceptor("allow", guard.clone());
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = weather_agent(&client, &weather, hooks);
    let run = agent.run("Get weather for Seattle");
    let answer = play(run, false).await.end.unwrap();
    assert_eq!(answer.messages.last().unwrap().text(), "Final response");
    assert_eq!(weather.places(), ["Seattle"]);
    assert_eq!(records.points(), FULL_TOOL_RUN);
    let records = records.all();
    for (number, record) in (0..).zip(&records) {
        assert_eq!(record.session_id, records[0].session_id);
        assert_eq!(record.sequence, number);
        assert_eq!(record.declaration.as_deref(), Some(VERSION));
        assert_eq!(record.verdicts[0].name.as_deref(), Some("allow"));
    }
    assert_eq!(guard.at("pre_tool_call")[0]["tool_call"]["id"], "call_1");
}

#[tokio::test]
async fn test_declaration_all_input_forms_build_the_same_enforcement() {
    let mut egress = binding("egress");
    egress["at"] = json!(["output"]);
    let value = raw([binding("allow"), egress]);
    let path = std::env::temp_dir().join(format!("agent-hooks-{}.json", std::process::id()));
    std::fs::write(&path, value.to_string()).unwrap();
    let forms = [
        DeclaredHooks::new(HostDeclaration::from_value(value.clone()).unwrap()),
        DeclaredHooks::new(HostDeclaration::from_json(&value.to_string()).unwrap()),
        DeclaredHooks::from_path(path.to_str().unwrap()).unwrap(),
        DeclaredHooks::from_path(&path).unwrap(),
    ];
    std::fs::remove_file(path).unwrap();
    let mut summaries = BTreeSet::new();
    for hooks in forms {
        let records = Records::default();
        let hooks = hooks.interceptor("allow", Allow::default());
        let hooks = hooks.interceptor("egress", Allow::default());
        let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
        let agent = agent(&FakeClient::default(), hooks);
        play(agent.run("hello"), false).await.end.unwrap();
        let summary = records.all().into_iter().map(|record| {
            assert_eq!(record.declaration.as_deref(), Some(VERSION));
            let names = record.verdicts.into_iter().map(|verdict| verdict.name);
            let names: Vec<_> = names.collect();
            format!(
                "{} {} {names:?}",
                record.interception_point,
                record.verdict.decision.as_str()
            )
        });
        summaries.insert(summary.collect::<Vec<_>>());
    }
    assert_eq!(summaries.len(), 1);
}

#[tokio::test]
async fn test_declaration_runs_are_separate_sessions() {
    let (hooks, records) = allowing(document([binding("allow")]));
    let agent = agent(&FakeClient::default(), hooks);
    for text in ["first turn", "second turn"] {
        play(agent.run(text), false).await.end.unwrap();
    }
    let records = records.all();
    let (first, second) = records.split_at(PLAIN_RUN.len());
    assert_ne!(first[0].session_id, second[0].session_id);
    for run in [first, second] {
        assert_eq!(points(run), PLAIN_RUN);
        for (number, record) in (0..).zip(run) {
            assert_eq!(record.sequence, number);
            assert_eq!(record.session_id, run[0].session_id);
        }
    }
}

#[test]
fn test_declaration_refusal_raises_at_construction() {
    let with = |key: &str, value: Value| {
        let mut document = raw([]);
        document[key] = value;
        document
    };
    let unbuffered = json!({"buffered_output": false, "exposure_bound": "one-chunk"});
    let cases = [
        (with("surprise", json!(true)), "unknown_field"),
        (
            with("declaration", json!("agent-hooks-declaration/0.1")),
            "version_unsupported",
        ),
        (
            json!({"declaration": VERSION, "bindings": []}),
            "surface_unsupported",
        ),
        (with("surface", unbuffered), "surface_unsupported"),
        (
            raw([json!({"id": "guard", "kind": "acme.guard"})]),
            "kind_unknown",
        ),
        (raw([binding("allow")]), "kind_unknown"),
    ];
    for (value, class) in cases {
        // Some of it is wrong in itself, and the rest does not fit to this framework.
        let refused = match HostDeclaration::from_value(value) {
            Err(refused) => refused,
            Ok(document) => {
                let error = DeclaredHooks::new(document).middleware().err().unwrap();
                assert_eq!(error.kind(), ErrorKind::InvalidValue);
                refusal(&error).clone()
            }
        };
        assert_eq!(refused.class.as_str(), class);
        assert_eq!(refused.code(), format!("declaration_error:{class}"));
    }
}

#[test]
fn test_declaration_posture_must_name_the_framework_posture() {
    let value = json!({"declaration": VERSION, "bindings": []});
    let document = HostDeclaration::from_value(value).unwrap();
    let error = DeclaredHooks::new(document).middleware().err().unwrap();
    assert!(error.message().contains("terminate"), "{error}");
    let refused = refusal(&error);
    assert_eq!(refused.class, DeclarationErrorClass::SurfaceUnsupported);
    let pointer = &refused.findings[0].pointer;
    assert_eq!(pointer, "/configuration/posture/tool_seam_host_error");
}

#[test]
fn test_declaration_with_zero_bindings_is_rejected_at_construction() {
    let error = DeclaredHooks::new(document([])).middleware().err().unwrap();
    assert!(error.message().contains("at least one binding"), "{error}");
}

#[tokio::test]
async fn test_declaration_per_point_bindings_dispatch_only_where_bound() {
    let mut egress = binding("egress");
    egress["at"] = json!(["output"]);
    let records = Records::default();
    let hooks = DeclaredHooks::new(document([binding("allow"), egress]));
    let hooks = hooks.interceptor("allow", Allow::default());
    let hooks = hooks.interceptor("egress", deny("output", "egress_blocked"));
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = agent(&FakeClient::default(), hooks);
    assert_eq!(
        play(agent.run("hello"), false).await.reason(),
        "egress_blocked"
    );
    for record in records.all() {
        let names: Vec<_> = record
            .verdicts
            .iter()
            .filter_map(|one| one.name.as_deref())
            .collect();
        let is_output = record.interception_point.as_str() == "output";
        let expected: &[_] = if is_output {
            &["allow", "egress"]
        } else {
            &["allow"]
        };
        assert_eq!(names, expected);
        assert_eq!(record.interceptors_registered as usize, expected.len());
        assert_eq!(record.verdict.decision.permits(), !is_output);
    }
}

#[tokio::test]
async fn test_declaration_configuration_selects_evaluate_only() {
    let (records, weather) = (Records::default(), Weather::new());
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let mut value = raw([binding("guard")]);
    value["configuration"]["mode"] = json!("evaluate_only");
    let hooks = DeclaredHooks::new(HostDeclaration::from_value(value).unwrap());
    let hooks = hooks.interceptor("guard", deny("pre_tool_call", "would_block"));
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = weather_agent(&client, &weather, hooks);
    play(agent.run("get the weather"), false).await.end.unwrap();
    assert_eq!(weather.places(), ["Seattle"]);
    let mut no = records.all();
    no.retain(|record| !record.verdict.decision.permits());
    assert_eq!((no.len(), no[0].mode), (1, EnforcementMode::EvaluateOnly));
}

/// A document that is no object. The builder takes only a checked document, so the refusal comes before it.
#[test]
fn test_declaration_non_mapping_value_gets_the_sdk_refusal() {
    for value in [json!(["not", "a", "document"]), json!(42), json!(null)] {
        let refused = HostDeclaration::from_value(value).unwrap_err();
        assert_eq!(refused.class, DeclarationErrorClass::Malformed);
        assert_eq!(refused.findings[0].pointer, "");
    }
}

#[test]
fn test_declaration_unreadable_path_is_refused() {
    let missing = std::env::temp_dir().join("agent-hooks-that-nobody-wrote.json");
    // A text is a path, and never the document itself.
    let text = raw([binding("allow")]).to_string();
    for path in [missing.to_str().unwrap(), &text] {
        let error = DeclaredHooks::from_path(path).err().unwrap();
        let refused = refusal(&error);
        assert_eq!(refused.class, DeclarationErrorClass::Unreadable);
        assert_eq!(refused.findings[0].pointer, "");
    }
}

#[tokio::test]
async fn test_declaration_streaming_run_is_buffered() {
    let parts = vec![update(vec!["Final ".into()]), update(vec!["answer".into()])];
    let client = FakeClient::new([Reply::from(parts)]);
    let (hooks, records) = allowing(document([binding("allow")]));
    let agent = agent(&client, hooks);
    let mut stream = agent.run("hello").stream();
    let mut text = in_time(stream.next()).await.unwrap().unwrap().text();
    assert_eq!(records.points(), PLAIN_RUN);
    while let Some(update) = in_time(stream.next()).await {
        text += &update.unwrap().text();
    }
    assert_eq!(text, "Final answer");
    assert_eq!(
        in_time(stream.finish()).await.unwrap().text(),
        "Final answer"
    );
    assert_eq!(records.points(), PLAIN_RUN);
}

#[tokio::test]
async fn test_declaration_built_emitter_works_with_a_host_owned_session() {
    let records = Records::default();
    let posture = agent_framework_agent_hooks::sdk::declaration::ToolSeamPosture::Terminate;
    let capabilities = ["model_calls", "tool_calls", "host_declaration"].map(str::to_owned);
    let registry = HostRegistry::new(HostSurface::from_capabilities(capabilities, posture));
    let registry = registry.kind(
        "acme.allow",
        Box::new(|_, _| Ok(Box::new(Allow::default()))),
    );
    let document = document([json!({"id": "allow", "kind": "acme.allow"})]);
    let emitter = InterceptionEmitter::from_declaration(document, &registry.unwrap());
    let mut emitter = emitter.unwrap();
    emitter.set_record_sink(records.sink());
    let builder = AgentContextBuilder::new("host-agent", "agent-framework", "session-1");
    let session = HostSession::new(emitter, builder);
    let agent = agent(&FakeClient::default(), session.middleware());
    let start = session.emit(|builder| builder.agent_startup(Vec::new()));
    start.await.unwrap();
    for text in ["first turn", "second turn"] {
        play(agent.run(text), false).await.end.unwrap();
    }
    let end = session.emit(|builder| builder.agent_shutdown("completed"));
    end.await.unwrap();
    let records = records.all();
    assert_eq!(records.len(), 10);
    for (number, record) in (0..).zip(records) {
        assert_eq!(
            (record.session_id.as_str(), record.sequence),
            ("session-1", number)
        );
        assert_eq!(record.declaration.as_deref(), Some(VERSION));
    }
}
