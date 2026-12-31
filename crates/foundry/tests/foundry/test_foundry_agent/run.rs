use std::sync::{Arc, Mutex};

use agent_framework_agent::{AgentTool, ChatAgent, OwnKeys};
use agent_framework_core::types::{AgentResponse, JsonMap};
use agent_framework_core::{Agent, AgentExt as _, Session, ToolContext, Values};
use agent_framework_foundry::FoundryAgent;
use agent_framework_foundry::agent::HOSTED_SESSION_KEY;
use serde_json::{Value, json};

use crate::agents::{Script, answered, calls_function, function};
use crate::requests::{open, run};

fn handle(session: &Session) -> Option<Value> {
    session.get(HOSTED_SESSION_KEY).unwrap()
}

/// Runs the agent on this session, as a stream or not, and reads all of it.
fn ask(agent: &FoundryAgent, session: &Session, is_streamed: bool) -> AgentResponse {
    let run_ = agent.run("hi").session(session);
    run(async {
        if is_streamed {
            run_.stream().finish().await
        } else {
            run_.await
        }
    })
    .unwrap()
}

#[test]
fn test_raw_foundry_agent_prepare_run_context_injects_agent_session_id_from_state() {
    let service = Script::new([answered("hi", json!({"id": "caresp_123"}))]);
    let defaults = open(json!({"extra_body": {"default": "value"}}));
    let agent = service.client().as_agent(|agent| agent.options(&defaults));
    let session = Session::new();
    session.set_service_id(Some("caresp_123".into()));
    session.set(HOSTED_SESSION_KEY, json!("agent-session-123"));
    let options = open(json!({"extra_body": {"runtime": "value"}}));
    let agent = agent.unwrap();
    run(async { agent.run("hi").session(&session).options(options).await }).unwrap();
    assert_eq!(session.service_id(), Some(json!("caresp_123")));
    let [body] = <[_; 1]>::try_from(service.bodies()).unwrap();
    assert_eq!(body["default"], "value");
    assert_eq!(body["runtime"], "value");
    assert_eq!(body["agent_session_id"], "agent-session-123");
    assert_eq!(body["previous_response_id"], "caresp_123");
}

#[test]
fn test_foundry_agent_updates_session_from_response_ids() {
    let fields = json!({"id": "caresp_123", "agent_session_id": "agent-session-123"});
    let service = Script::new([answered("hi", fields)]);
    let session = Session::new();
    ask(&service.agent(), &session, false);
    assert_eq!(session.service_id(), Some(json!("caresp_123")));
    assert_eq!(handle(&session), Some(json!("agent-session-123")));
}

#[test]
fn test_foundry_agent_updates_session_from_streaming_agent_session_id() {
    let fields = json!({"agent_session_id": "agent-session-123"});
    let service = Script::new([answered("hi", fields)]);
    let session = Session::new();
    ask(&service.agent(), &session, true);
    assert_eq!(handle(&session), Some(json!("agent-session-123")));
}

#[test]
fn test_foundry_chat_client_updates_function_loop_continuation_state() {
    for (is_streamed, has_session) in [(false, true), (true, true), (false, false), (true, false)] {
        let first = json!({"id": "caresp_123", "agent_session_id": "agent-session-123"});
        let service = Script::new([
            calls_function(first),
            answered("done", json!({"id": "caresp_124"})),
        ]);
        let agent = service.client().as_agent(|agent| agent.tools(function()));
        let (agent, session) = (agent.unwrap(), Session::new());
        if has_session {
            ask(&agent, &session, is_streamed);
            assert_eq!(session.service_id(), Some(json!("caresp_124")));
            assert_eq!(handle(&session), Some(json!("agent-session-123")));
        } else if is_streamed {
            run(async { agent.run("hi").stream().finish().await }).unwrap();
        } else {
            run(async { agent.run("hi").await }).unwrap();
        }
        let [first, second] = <[_; 2]>::try_from(service.bodies()).unwrap();
        assert_eq!(first.get("agent_session_id"), None);
        assert_eq!(second["previous_response_id"], "caresp_123");
        assert_eq!(second["agent_session_id"], "agent-session-123");
    }
}

#[test]
fn test_run_non_streaming_surfaces_oauth_consent_request() {
    let link = "https://consent-host.example.com/login?data=abc123";
    let mut answer = answered("", json!({"status": "incomplete"}));
    answer["output"] = json!([{
        "type": "oauth_consent_request",
        "id": "oauth-item-1",
        "consent_link": link,
        "server_label": "github",
    }]);
    let service = Script::new([answer]);
    let answer = run(async { service.agent().run("List my repos").await }).unwrap();
    let contents: Vec<_> = answer
        .messages
        .iter()
        .flat_map(|it| it.contents.clone())
        .collect();
    let [consent] = <[_; 1]>::try_from(crate::foundry::consents(&contents)).unwrap();
    assert_eq!(consent["consent_link"], link);
}

/// Two agents work for a parent, and the first one two times.
fn isolated(children: [Arc<dyn Agent>; 2], service: &Script, parent_handle: Option<&str>) {
    let parent = Session::new();
    parent.set_service_id(Some("parent-response".into()));
    parent.set("ordinary", json!("parent-value"));
    if let Some(handle) = parent_handle {
        parent.set(HOSTED_SESSION_KEY, json!(handle));
    }
    let updates = Arc::new(Mutex::new(Vec::new()));
    let [first, second] = children;
    for child in [&first, &second, &first] {
        let seen = Arc::clone(&updates);
        let tool = AgentTool::new(Arc::clone(child)).shares_session();
        let tool = tool.on_update(move |update, _| {
            seen.lock().unwrap().push(update);
            std::future::ready(())
        });
        let tool = tool.build().unwrap();
        let context = ToolContext {
            session: Some(parent.clone()),
            values: Values::new().with(OwnKeys::new([HOSTED_SESSION_KEY])),
            ..ToolContext::default()
        };
        let task = JsonMap::from_iter([("task".to_owned(), json!("Run child"))]);
        let result = run(tool.invoke(task, context)).unwrap();
        let texts: Vec<_> = result.iter().map(|it| it.as_text()).collect();
        assert_eq!(texts, [Some("done")]);
    }
    for body in service.bodies() {
        assert_eq!(body.get("agent_session_id"), None);
        assert_eq!(body.get("previous_response_id"), None);
    }
    assert_eq!(service.bodies().len(), 3);
    let updates = updates.lock().unwrap();
    assert!(updates.iter().any(|update| update.text() == "done"));
    assert_eq!(handle(&parent), parent_handle.map(Value::from));
    let ordinary: Option<Value> = parent.get("ordinary").unwrap();
    assert_eq!(ordinary, Some(json!("parent-value")));
    assert_eq!(parent.service_id(), Some(json!("parent-response")));
}

#[test]
fn test_foundry_agent_tools_isolate_service_state_between_children() {
    for parent_handle in [None, Some("parent-agent-session")] {
        for is_plain in [false, true] {
            let answer = |index| {
                let id = format!("child-response-{index}");
                let handle = format!("child-agent-session-{index}");
                answered("done", json!({"id": id, "agent_session_id": handle}))
            };
            let service = Script::new((1..=3).map(answer));
            let child = |name: &str| -> Arc<dyn Agent> {
                let client = service.client();
                if is_plain {
                    let agent = ChatAgent::builder(client).name(name);
                    Arc::new(agent.build().unwrap())
                } else {
                    Arc::new(client.as_agent(|agent| agent.name(name)).unwrap())
                }
            };
            let children = [child("first-child"), child("second-child")];
            isolated(children, &service, parent_handle);
        }
    }
}
