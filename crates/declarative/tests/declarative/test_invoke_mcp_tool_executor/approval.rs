mod test_approval_flow {
    use agent_framework_declarative::{
        AllowedValues, McpToolApprovalRequest, ToolApprovalResponse,
    };
    use serde_json::{Value, json};

    use super::super::{URL, definition, factory, flow};
    use crate::support::flow::{Flow, Ran, STATE, say};
    use crate::support::http::pairs;
    use crate::support::mcp::StubMcp;

    /// Where the key of the check is in the state of the run.
    const KEY: &str = "_declarative_mcp_header_binding_key";

    fn question(ran: &Ran) -> McpToolApprovalRequest {
        let [one] = <[_; 1]>::try_from(ran.requests::<McpToolApprovalRequest>()).unwrap();
        one
    }

    /// A workflow whose header comes from the variable `Local.selector`.
    fn selecting(stub: &StubMcp) -> Flow {
        let mut definition = definition(json!({
            "requireApproval": true,
            "arguments": {"q": "reviewed"},
            "headers": {
                "Authorization": "=If(Local.selector = \"first\", Env.FIRST, Env.SECOND)",
            },
        }));
        let start = json!({"kind": "SetValue", "path": "Local.selector", "value": "first"});
        definition["actions"]
            .as_array_mut()
            .unwrap()
            .insert(0, start);
        let values = AllowedValues::none()
            .with("FIRST", "context-first")
            .with("SECOND", "context-second");
        Flow::with(factory(stub.clone()).allowed_values(values), definition)
    }

    /// Python makes a graph by hand in which a second question changes the variable. Here the test changes it in the saved run.
    #[tokio::test]
    async fn test_auth_context_binding_survives_workflow_resume() {
        for restores in [false, true] {
            for changes in [false, true] {
                let stub = StubMcp::text("hello");
                let flow = selecting(&stub);
                let asked = question(&flow.run(json!({})).await);
                let workflow = if restores {
                    selecting(&stub).workflow
                } else {
                    flow.workflow.clone()
                };
                let change = |saved: &mut Value| {
                    // Neither the saved run nor the question has a value of a header, and the question does not have the key.
                    let key = saved["state"][KEY].as_str().unwrap();
                    assert!(!format!("{asked:?}").contains(key));
                    for text in [saved.to_string(), format!("{asked:?}")] {
                        assert!(!text.contains("context-"), "{text}");
                    }
                    if changes {
                        saved["state"][STATE]["Local"]["selector"] = "second".into();
                    }
                };
                let yes = ToolApprovalResponse::approve;
                let next = flow.restored(workflow, change, &asked.request_id, yes());
                let (flow, ran) = next.await;
                if changes {
                    assert_eq!(stub.got().len(), 0);
                    let again = question(&ran);
                    assert_ne!(again.request_id, asked.request_id);
                    assert_eq!(again.arguments, asked.arguments);
                    assert!(!format!("{again:?}").contains("context-"));
                    flow.answer(&again.request_id, yes()).await;
                } else {
                    assert_eq!(ran.result.requests().len(), 0);
                }
                let value = if changes {
                    "context-second"
                } else {
                    "context-first"
                };
                let sent = stub.one();
                assert_eq!(sent.headers, pairs(&[("Authorization", value)]));
                assert_eq!(Value::Object(sent.arguments), json!({"q": "reviewed"}));
                assert!(sent.is_approved);
            }
        }
    }

    #[tokio::test]
    async fn test_approval_required_emits_request_and_yields() {
        for needs_approval in [json!(true), json!("Yes"), json!("=1 = 1"), json!(1)] {
            let stub = StubMcp::text("hello");
            let fields = json!({
                "requireApproval": needs_approval,
                "arguments": {"q": "x"},
                "headers": {"Authorization": "Bearer SECRET"},
                "output": {"result": "Local.Result"},
            });
            let ran = flow(stub.clone(), fields).run(json!({})).await;
            let question = question(&ran);
            assert_eq!(question.tool_name, "search");
            assert_eq!(Value::Object(question.arguments.clone()), json!({"q": "x"}));
            assert_eq!(question.header_names, ["Authorization"]);
            assert!(!format!("{question:?}").contains("SECRET"));
            assert_eq!(ran.outputs(), [""; 0]);
            assert_eq!(stub.got().len(), 0);
        }
    }

    #[tokio::test]
    async fn test_approval_response_approved_invokes_handler() {
        let stub = StubMcp::text(r#"{"ok":true}"#);
        let fields = json!({
            "requireApproval": true,
            "arguments": {"q": "x"},
            "headers": {"Authorization": "Bearer tk"},
            "output": {"result": "Local.Result"},
        });
        let flow = flow(stub.clone(), fields);
        let id = question(&flow.run(json!({})).await).request_id;
        let ran = flow.answer(&id, ToolApprovalResponse::approve()).await;
        let sent = stub.one();
        assert_eq!(
            (sent.server_url.as_str(), sent.tool_name.as_str()),
            (URL, "search")
        );
        assert_eq!(Value::Object(sent.arguments), json!({"q": "x"}));
        assert_eq!(sent.headers, pairs(&[("Authorization", "Bearer tk")]));
        assert_eq!(ran.result.requests().len(), 0);
        assert_eq!(ran.get("Local.Result"), &json!([{"ok": true}]));
    }

    #[tokio::test]
    async fn test_approval_response_rejected_assigns_error() {
        let stub = StubMcp::text("hello");
        let fields = json!({"requireApproval": true, "output": {"result": "Local.Result"}});
        let flow = flow(stub.clone(), fields);
        let id = question(&flow.run(json!({})).await).request_id;
        let answer = ToolApprovalResponse::reject().because("not authorized");
        let ran = flow.answer(&id, answer).await;
        assert_eq!(stub.got().len(), 0);
        assert_eq!(
            ran.get("Local.Result"),
            "Error: MCP tool invocation was not approved by user."
        );
        // An answer of the other kind is no yes.
        assert!(flow.try_answer(&id, say("yes")).await.is_err());
    }
}
