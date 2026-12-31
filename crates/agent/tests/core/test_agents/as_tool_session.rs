//! An agent as a tool: its own session, or the state of the outer one.

use std::sync::{Arc, Mutex};

use agent_framework_agent::{AgentTool, ChatAgent, OwnKeys};
use agent_framework_core::types::{Content, Error, ErrorKind, FunctionCall, Result};
use agent_framework_core::{
    AgentExt, ClientInfo, RunRequest, Session, Tool, ToolContext, ToolError, Values, keys,
};
use agent_framework_testkit::{FakeClient, Reply, answer, in_time, results, say};
use serde_json::{Value, json};

use crate::support::{Seen, map};

fn sub_agent(client: FakeClient) -> ChatAgent {
    let builder = ChatAgent::builder(client).name("SubAgent");
    builder.description("Sub agent").build().unwrap()
}

/// Calls the tool as a loop of the program does it. `keys`: what it says about the outer agent.
async fn call(tool: AgentTool, session: &Session, keys: Option<OwnKeys>) -> Result<(), ToolError> {
    let values = Values::new();
    let context = ToolContext {
        session: Some(session.clone()),
        values: keys.map_or(values.clone(), |keys| values.with(keys)),
        ..ToolContext::default()
    };
    let tool = tool.build().unwrap();
    in_time(tool.invoke(map(json!({"task": "Hello"})), context)).await?;
    Ok(())
}

fn number(session: &Session, key: &str) -> i64 {
    session
        .get::<Value>(key)
        .unwrap()
        .unwrap()
        .as_i64()
        .unwrap()
}

/// Remembers the session of each run.
fn sessions(client: FakeClient) -> (AgentTool, Arc<Mutex<Vec<Session>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let list = Arc::clone(&seen);
    let agent = Seen {
        agent: sub_agent(client),
        look: move |request: &RunRequest| {
            list.lock().unwrap().push(request.session.clone().unwrap());
        },
    };
    (AgentTool::new(agent), seen)
}

#[tokio::test]
async fn test_chat_agent_as_tool_propagate_session_true() {
    let (tool, seen) = sessions(FakeClient::default());
    let outer = Session::with_id("parent-session-123");
    outer.set("shared_key", "shared_value".to_owned());
    call(tool.shares_session(), &outer, Some(OwnKeys::default()))
        .await
        .unwrap();
    let inner = seen.lock().unwrap()[0].clone();
    assert_eq!(inner.id(), "parent-session-123");
    assert_eq!(inner.service_id(), None);
    let shared = Some("shared_value".to_owned());
    assert_eq!(inner.get("shared_key").unwrap(), shared);
    assert_eq!(outer.get("shared_key").unwrap(), shared);
    // It is a copy.
    inner.set("later", 1);
    assert!(!outer.contains("later"));
}

#[tokio::test]
async fn test_chat_agent_as_tool_uses_private_session_by_default() {
    let (tool, seen) = sessions(FakeClient::default());
    let outer = Session::with_id("parent-session-456");
    outer.set("secret", 1);
    call(tool, &outer, None).await.unwrap();
    let inner = seen.lock().unwrap()[0].clone();
    assert_ne!(inner.id(), outer.id());
    assert!(!inner.contains("secret"));
    assert_eq!(inner.service_id(), None);
}

#[tokio::test]
async fn test_chat_agent_as_tool_propagate_session_shares_state() {
    let agent = Seen {
        agent: sub_agent(FakeClient::default()),
        look: |request: &RunRequest| {
            let session = request.session.as_ref().unwrap();
            session.set("counter", number(session, "counter") + 1);
        },
    };
    let outer = Session::with_id("shared-session");
    outer.set("counter", 0);
    let tool = AgentTool::new(agent).shares_session();
    call(tool, &outer, Some(OwnKeys::default())).await.unwrap();
    assert_eq!(number(&outer, "counter"), 1);
}

#[tokio::test]
async fn test_chat_agent_as_tool_direct_propagation_requires_parent_provider_ownership() {
    let (tool, seen) = sessions(FakeClient::default());
    let outer = Session::new();
    outer.set("parent_provider_session", "parent-handle".to_owned());
    let error = call(tool.shares_session(), &outer, None).await;
    let Err(ToolError::Failed(error)) = error else {
        panic!("it must not guess: {error:?}");
    };
    let text = "parent provider-owned session state";
    assert!(error.message().contains(text));
    assert!(seen.lock().unwrap().is_empty());
    let expected = map(json!({"parent_provider_session": "parent-handle"}));
    assert_eq!(outer.state().unwrap(), expected);
}

#[tokio::test]
async fn test_chat_agent_as_tool_direct_propagation_uses_explicit_parent_provider_ownership() {
    let agent = Seen {
        agent: sub_agent(FakeClient::default()),
        look: |request: &RunRequest| {
            let session = request.session.as_ref().unwrap();
            assert!(!session.contains("parent_provider_session"));
            session.set("counter", number(session, "counter") + 1);
            session.set("parent_provider_session", "child-handle".to_owned());
        },
    };
    let outer = Session::new();
    outer.set("parent_provider_session", "parent-handle".to_owned());
    outer.set("counter", 0);
    let keys = Some(OwnKeys::new(["parent_provider_session"]));
    let tool = AgentTool::new(agent).shares_session();
    call(tool, &outer, keys).await.unwrap();
    let handle = outer.get("parent_provider_session").unwrap();
    assert_eq!(handle, Some("parent-handle".to_owned()));
    assert_eq!(number(&outer, "counter"), 1);
}

#[tokio::test]
async fn test_chat_agent_as_tool_propagate_session_isolates_provider_owned_state() {
    for handle in [None, Some("parent-provider-session")] {
        let outer = Session::with_id("shared-session");
        outer.set_service_id(Some("parent-service-session".into()));
        outer.set("counter", 0);
        outer.set("ordinary", "parent-value".to_owned());
        if let Some(handle) = handle {
            outer.set("provider_session", handle.to_owned());
            outer.set("client_provider_session", handle.to_owned());
        }
        let info = ClientInfo {
            session_keys: &["client_provider_session"],
            ..ClientInfo::default()
        };
        let seen = Arc::new(Mutex::new(Vec::new()));
        for name in ["FirstChild", "SecondChild", "FirstChild"] {
            let client = FakeClient::default().with_info(info.clone());
            let agent = ChatAgent::builder(client).name(name);
            let agent = agent.session_key("provider_session").build().unwrap();
            let list = Arc::clone(&seen);
            let look = move |request: &RunRequest| {
                let session = request.session.as_ref().unwrap();
                let mut list = list.lock().unwrap();
                list.push(session.state().unwrap());
                let count = list.len();
                assert_eq!(session.service_id(), None);
                session.set("counter", number(session, "counter") + 1);
                session.set("ordinary", format!("child-value-{count}"));
                session.set("provider_session", format!("child-{count}"));
                session.set("client_provider_session", format!("client-{count}"));
                session.set_service_id(Some(format!("child-service-{count}").into()));
            };
            let tool = AgentTool::new(Seen { agent, look }).shares_session();
            let keys = OwnKeys::new(["provider_session", "client_provider_session"]);
            call(tool, &outer, Some(keys)).await.unwrap();
        }
        let expected = [
            json!({"counter": 0, "ordinary": "parent-value"}),
            json!({"counter": 1, "ordinary": "child-value-1"}),
            json!({"counter": 2, "ordinary": "child-value-2"}),
        ];
        assert_eq!(*seen.lock().unwrap(), expected.map(map));
        let mut expected = map(json!({"counter": 3, "ordinary": "child-value-3"}));
        if let Some(handle) = handle {
            expected.insert("provider_session".to_owned(), handle.into());
            expected.insert("client_provider_session".to_owned(), handle.into());
        }
        assert_eq!(outer.state().unwrap(), expected);
        assert_eq!(outer.service_id(), Some("parent-service-session".into()));
    }
}

#[tokio::test]
async fn test_chat_agent_as_tool_isolates_distinct_parent_provider_state() {
    for (is_streamed, child_has_keys) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let list = Arc::clone(&seen);
        let schema = json!({"type": "object", "properties": {}});
        let inspect = Tool::with_schema(
            "inspect_state",
            "",
            schema,
            move |_: Value, context: ToolContext| {
                let session = context.session.unwrap();
                list.lock().unwrap().push(session.state().unwrap());
                session.set("parent_provider", json!({"values": ["child"]}));
                session.remove("parent_removed");
                session.set("parent_client_provider", "child".to_owned());
                session.remove("parent_client_removed");
                session.set("counter", number(&session, "counter") + 1);
                if child_has_keys {
                    session.set("child_provider", "child".to_owned());
                }
                std::future::ready("State inspected.")
            },
        );
        let call: Content = FunctionCall::new("inspect", "inspect_state", "{}").into();
        let client = FakeClient::new([answer(vec![call]), say("Child completed.")]);
        let mut child = ChatAgent::builder(client).tools(inspect);
        if child_has_keys {
            child = child.session_key("child_provider");
        }
        let delegate = child.build().unwrap().as_tool().name("delegate");
        let delegate = delegate.shares_session().build().unwrap();

        let task = r#"{"task": "Inspect the delegated session"}"#;
        let call: Content = FunctionCall::new("delegate", "delegate", task).into();
        let info = ClientInfo {
            session_keys: &["parent_client_provider", "parent_client_removed"],
            ..ClientInfo::default()
        };
        let client = FakeClient::new([answer(vec![call]), say("Parent completed.")]);
        let parent = ChatAgent::builder(client.with_info(info)).tools(delegate);
        let parent = parent
            .session_key("parent_provider")
            .session_key("parent_removed");
        let parent = parent.build().unwrap();
        let outer = Session::new();
        outer.set("parent_provider", json!({"values": ["parent"]}));
        outer.set("parent_removed", "parent".to_owned());
        outer.set("parent_client_provider", "parent-client".to_owned());
        outer.set("parent_client_removed", "parent-client".to_owned());
        outer.set("counter", 0);
        let mut expected = outer.state().unwrap();
        expected.insert("counter".to_owned(), 1.into());

        // A caller cannot say that the agent owns nothing.
        let run = parent
            .run("Delegate.")
            .session(&outer)
            .value(OwnKeys::default());
        let result = if is_streamed {
            in_time(run.stream().finish()).await.unwrap()
        } else {
            in_time(run).await.unwrap()
        };
        assert_eq!(
            results(&result.messages),
            [("delegate", "Child completed.")]
        );
        assert_eq!(result.text(), "Parent completed.");
        let mut seen = seen.lock().unwrap().clone();
        for state in &mut seen {
            // The run of the child writes down its own calls.
            assert!(state.remove(keys::OPEN_BATCH).is_some());
        }
        assert_eq!(seen, [map(json!({"counter": 0}))]);
        let mut state = outer.state().unwrap();
        state.retain(|key, _| expected.contains_key(key) || key == "child_provider");
        assert_eq!(state, expected);
    }
}

#[tokio::test]
async fn test_chat_agent_as_tool_propagate_session_clears_service_session_id() {
    let (tool, seen) = sessions(FakeClient::default());
    let outer = Session::with_id("shared-session");
    outer.set_service_id(Some("resp_parent_abc123".into()));
    outer.set("data", "shared".to_owned());
    call(tool.shares_session(), &outer, Some(OwnKeys::default()))
        .await
        .unwrap();
    let inner = seen.lock().unwrap()[0].clone();
    assert_eq!(inner.service_id(), None);
    assert_eq!(inner.get("data").unwrap(), Some("shared".to_owned()));
    assert_eq!(outer.service_id(), Some("resp_parent_abc123".into()));
}

#[tokio::test]
async fn test_chat_agent_as_tool_propagate_session_restores_service_session_id_on_error() {
    let failure = Error::new(ErrorKind::ChatClient, "Child agent failed");
    let (tool, _) = sessions(FakeClient::new([Reply::from(failure)]));
    let outer = Session::with_id("shared-session");
    outer.set_service_id(Some("resp_parent_xyz789".into()));
    let error = call(tool.shares_session(), &outer, None).await;
    let Err(ToolError::Failed(error)) = error else {
        panic!("the error must come to the caller: {error:?}");
    };
    assert_eq!(error.message(), "Child agent failed");
    assert_eq!(outer.service_id(), Some("resp_parent_xyz789".into()));
}

#[tokio::test]
async fn test_chat_agent_as_tool_propagate_session_no_service_session_id() {
    let agent = Seen {
        agent: sub_agent(FakeClient::default()),
        look: |request: &RunRequest| {
            let session = request.session.as_ref().unwrap();
            assert_eq!(session.service_id(), None);
            session.set_service_id(Some("resp_child_leaked".into()));
        },
    };
    let outer = Session::with_id("shared-session");
    let tool = AgentTool::new(agent).shares_session();
    call(tool, &outer, None).await.unwrap();
    assert_eq!(outer.service_id(), None);
}
