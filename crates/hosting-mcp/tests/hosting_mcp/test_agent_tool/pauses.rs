//! A run that asks a person.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, JsonMap, Message, Role};
use agent_framework_core::{Agent as _, RunRequest, Tool, ToolError};
use agent_framework_hosting::AgentState;
use agent_framework_hosting_mcp::{AgentMcpTool, mcp_from_run};
use agent_framework_testkit::{FakeClient, answer, in_time, saved_history, say};
use serde_json::json;

use crate::common::{ana, call, named, text};

fn gated(pause: &str) -> Tool {
    let schema = json!({"type": "object", "properties": {}});
    match pause {
        "declaration" => Tool::declaration("gated", "Test function", schema),
        "oauth" => Tool::with_schema("gated", "Test function", schema, |_: JsonMap, _| async {
            let ask = Content::consent_request("https://example.com/consent");
            Err::<String, _>(ToolError::NeedsInput(vec![ask]))
        }),
        _ => Tool::with_schema("gated", "Test function", schema, |_: JsonMap, _| async {
            "done".to_owned()
        })
        .needs_approval(),
    }
}

async fn check(pause: &str, has_text: bool, has_session: bool) {
    let mut contents = vec![Content::function_call("call-1", "gated", "{}")];
    if has_text {
        contents.insert(0, Content::text("Waiting for input"));
    }
    let client = FakeClient::new([answer(contents), say("Completed")]);
    let gated = gated(pause);
    let agent: ChatAgent = named(&client, "agent")
        .tools(gated.clone())
        .build()
        .unwrap();
    let state = AgentState::new(agent.clone());
    let mut tool = AgentMcpTool::builder(state.clone());
    let mut arguments = json!({"task": "hello"});
    if has_session {
        let id = json!({"type": "string"});
        tool = tool
            .parameter("session_id", id)
            .session_parameter("session_id");
        arguments["session_id"] = "session-1".into();
    }

    let result = call(&tool.build().unwrap(), "agent", &arguments)
        .await
        .unwrap();

    assert_eq!(result.is_error, Some(true));
    assert_eq!(text(&result), "Error executing tool agent");
    assert_eq!(client.calls(), 1);
    assert_eq!(gated.call_count(), u32::from(pause == "oauth"));
    if !has_session {
        return;
    }

    let key = state.key(&ana(), "session-1").unwrap();
    let session = state.session_store().load(&key).await.unwrap().unwrap();
    let messages = saved_history(&session);
    let contents = messages.iter().flat_map(|message| &message.contents);
    let requests: Vec<_> = contents
        .filter(|content| content.user_input_request)
        .collect();
    assert_eq!(requests.len(), 1, "{messages:?}");
    let request = requests[0];
    if pause != "approval" {
        let expected = match pause {
            "declaration" => "function_call",
            _ => "oauth_consent_request",
        };
        assert_eq!(request.type_name(), expected);
        // A consent has only the id of its service. The result next to it has the id of the call.
        let has_call = |content: &&&Content| {
            let result = content.as_function_result().map(|one| &one.call_id);
            let call = content.as_function_call().map(|one| &one.call_id);
            let wanted = if pause == "oauth" { result } else { call };
            wanted.is_some_and(|id| id == "call-1")
        };
        let contents: Vec<_> = messages.iter().flat_map(|one| &one.contents).collect();
        if pause == "oauth" {
            assert_eq!(contents.iter().filter(has_call).count(), 1);
        } else {
            assert!(has_call(&&request));
        }
        return;
    }
    let asked = request.as_approval_request().unwrap();
    let call = asked.function_call.as_function_call().unwrap();
    assert_eq!(call.call_id, "call-1");
    assert_eq!(call.name, "gated");

    let yes = request.to_approval_response(true).unwrap();
    let mut run = RunRequest::new(Message::new(Role::USER, vec![yes]));
    run.session = Some(session);
    let resumed = in_time(agent.respond(run).finish()).await.unwrap();

    let blocks = mcp_from_run(&resumed).unwrap();
    let texts: Vec<_> = blocks
        .iter()
        .map(|block| block.as_text().unwrap())
        .collect();
    assert_eq!(texts.len(), 1);
    assert_eq!(texts[0].text, "Completed");
    assert_eq!(gated.call_count(), 1);
    assert_eq!(client.calls(), 2);
}

#[tokio::test]
async fn test_agent_tool_rejects_input_pauses() {
    for pause in ["approval", "declaration", "oauth"] {
        for has_text in [false, true] {
            for has_session in [false, true] {
                check(pause, has_text, has_session).await;
            }
        }
    }
}
