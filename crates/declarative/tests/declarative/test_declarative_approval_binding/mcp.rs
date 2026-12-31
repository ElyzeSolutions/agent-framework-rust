mod test_mcp_tool_approval_binding {
    use agent_framework_declarative::{
        McpToolApprovalRequest, ToolApprovalResponse, WorkflowFactory,
    };
    use serde_json::{Value, json};

    use crate::support::flow::{Flow, Ran, STATE, after};
    use crate::support::http::pairs;
    use crate::support::mcp::StubMcp;

    const KEY: &str = "_declarative_mcp_header_binding_key";

    /// A workflow that asks before a call with these more fields. The argument and the conversation come from variables.
    fn flow(stub: &StubMcp, fields: Value) -> Flow {
        let mut action = json!({
            "kind": "InvokeMcpTool",
            "id": "mcp_action",
            "serverUrl": "https://mcp.example/api",
            "toolName": "search",
            "arguments": {"q": "=Local.q"},
            "requireApproval": true,
            "output": {"result": "Local.Result"},
        });
        let Value::Object(fields) = fields else {
            panic!("the fields must be an object")
        };
        action.as_object_mut().unwrap().extend(fields);
        let variables = json!({"Local.q": "real", "Local.target": "conv-original"});
        let factory = WorkflowFactory::new().mcp_tool_handler(stub.clone());
        let definition = json!({"name": "binding", "actions": after(variables, json!([action]))});
        Flow::with(factory, definition)
    }

    fn question(ran: &Ran) -> McpToolApprovalRequest {
        let [one] = <[_; 1]>::try_from(ran.requests::<McpToolApprovalRequest>()).unwrap();
        one
    }

    fn yes() -> ToolApprovalResponse {
        ToolApprovalResponse::approve()
    }

    #[tokio::test]
    async fn test_request_id_matches_framework_pending_key() {
        let ran = flow(&StubMcp::text("ok"), json!({})).run(json!({})).await;
        let id = &ran.result.requests()[0].request_id;
        assert_eq!(&question(&ran).request_id, id);
    }

    #[tokio::test]
    async fn test_resume_uses_request_payload_fields() {
        let stub = StubMcp::text("ok");
        let fields = json!({"serverLabel": "prod", "connection": {"name": "conn-A"}});
        let flow = flow(&stub, fields);
        let id = question(&flow.run(json!({})).await).request_id;
        let change = |saved: &mut Value| saved["state"][STATE]["Local"]["q"] = "other".into();
        let next = flow.restored(flow.workflow.clone(), change, &id, yes());
        next.await;
        let sent = stub.one();
        assert_eq!(sent.tool_name, "search");
        assert_eq!(sent.server_url, "https://mcp.example/api");
        assert_eq!(sent.server_label.as_deref(), Some("prod"));
        assert_eq!(Value::Object(sent.arguments), json!({"q": "real"}));
        assert_eq!(sent.connection_name.as_deref(), Some("conn-A"));
    }

    #[tokio::test]
    async fn test_truthy_malformed_response_does_not_invoke() {
        for approved in [json!(1), json!("true"), json!(null)] {
            let stub = StubMcp::text("ok");
            let flow = flow(&stub, json!({}));
            let id = question(&flow.run(json!({})).await).request_id;
            let answer = json!({"approved": approved, "reason": null});
            assert!(flow.try_answer(&id, answer).await.is_err());
            assert_eq!(stub.got().len(), 0);
        }
    }

    /// Two runs wait at the same time. The answers come in the other order.
    #[tokio::test]
    async fn test_concurrent_pending_mcp_approvals_do_not_swap() {
        let stub = StubMcp::text("ok");
        let call =
            |q: &str, name: &str| json!({"arguments": {"q": q}, "connection": {"name": name}});
        let one = flow(&stub, call("alpha", "conn-A"));
        let two = flow(&stub, call("beta", "conn-B"));
        let ask_one = question(&one.run(json!({})).await).request_id;
        let ask_two = question(&two.run(json!({})).await).request_id;
        assert!(one.try_answer(&ask_two, yes()).await.is_err());
        two.answer(&ask_two, yes()).await;
        one.answer(&ask_one, yes()).await;
        let sent = stub.got().into_iter();
        let sent = sent.map(|call| (call.arguments["q"].clone(), call.connection_name.unwrap()));
        assert_eq!(
            sent.collect::<Vec<_>>(),
            [
                (json!("beta"), "conn-B".to_owned()),
                (json!("alpha"), "conn-A".to_owned())
            ]
        );
    }

    /// The fields of the only open question of a saved run.
    fn asked<'v>(saved: &'v mut Value, id: &str) -> &'v mut Value {
        &mut saved["pending_request_info_events"][id]["data"]["value"]
    }

    #[tokio::test]
    async fn test_legacy_headers_require_fresh_approval() {
        let stub = StubMcp::text("ok");
        let flow = flow(&stub, json!({"headers": {"Authorization": "Bearer tk"}}));
        let first = question(&flow.run(json!({})).await);
        let id = &first.request_id;
        let change = |saved: &mut Value| {
            let asked = asked(saved, id).as_object_mut().unwrap();
            asked.remove("header_binding").unwrap();
            asked.remove("header_names").unwrap();
        };
        let next = flow.restored(flow.workflow.clone(), change, id, yes());
        let (flow, ran) = next.await;
        assert_eq!(stub.got().len(), 0);
        let again = question(&ran);
        assert_ne!(again.request_id, first.request_id);
        assert_eq!(again.arguments, first.arguments);
        flow.answer(&again.request_id, yes()).await;
        assert_eq!(stub.one().headers, pairs(&[("Authorization", "Bearer tk")]));
    }

    #[tokio::test]
    async fn test_changed_header_set_never_consumes_previous_approval() {
        for (headers, names) in [
            (json!({}), &[][..]),
            (json!({"Authorization": "different"}), &["Authorization"]),
            (json!({"X-Context": "added"}), &["X-Context"]),
        ] {
            let stub = StubMcp::text("ok");
            let first = flow(&stub, json!({"headers": {"Authorization": "original"}}));
            let id = question(&first.run(json!({})).await).request_id;
            let changed = flow(&stub, json!({"headers": headers})).workflow;
            let (next, ran) = first.restored(changed, |_| {}, &id, yes()).await;
            assert_eq!(stub.got().len(), 0);
            let again = question(&ran);
            assert_ne!(again.request_id, id);
            assert_eq!(again.header_names, names);
            let no = ToolApprovalResponse::reject();
            next.answer(&again.request_id, no).await;
            assert_eq!(stub.got().len(), 0);
        }
    }

    /// Asks with the first headers, and answers a workflow that has the second ones. Gives the calls and the new questions.
    async fn answered(first: Value, second: Value) -> (usize, usize) {
        let stub = StubMcp::text("ok");
        let before = flow(&stub, json!({"headers": first}));
        let id = question(&before.run(json!({})).await).request_id;
        let changed = flow(&stub, json!({"headers": second})).workflow;
        let (_, ran) = before.restored(changed, |_| {}, &id, yes()).await;
        (stub.got().len(), ran.result.requests().len())
    }

    #[tokio::test]
    async fn test_header_binding_normalizes_names_and_order() {
        let first = json!({"Authorization": "original", "X-Context": "context"});
        let second = json!({"x-context": "context", "authorization": "original"});
        assert_eq!(answered(first, second).await, (1, 0));
    }

    /// JSON has no order here, so the two values change their places.
    #[tokio::test]
    async fn test_duplicate_header_name_order_requires_reapproval() {
        let first = json!({"Authorization": "first", "authorization": "second"});
        let second = json!({"Authorization": "second", "authorization": "first"});
        assert_eq!(answered(first, second).await, (0, 1));
    }

    #[tokio::test]
    async fn test_fresh_executor_verifies_checkpoint_header_binding() {
        for keeps_key in [false, true] {
            let stub = StubMcp::text("ok");
            let headers = json!({"headers": {"Authorization": "original"}});
            let first = flow(&stub, headers.clone());
            let asked = question(&first.run(json!({})).await);
            let change = |saved: &mut Value| {
                let state = saved["state"].as_object_mut().unwrap();
                let key = state[KEY].as_str().unwrap().to_owned();
                assert!(!format!("{asked:?}").contains(&key));
                if !keeps_key {
                    state.remove(KEY);
                }
            };
            let fresh = flow(&stub, headers).workflow;
            let next = first.restored(fresh, change, &asked.request_id, yes());
            let (next, ran) = next.await;
            if !keeps_key {
                assert_eq!(stub.got().len(), 0);
                let again = question(&ran);
                assert_ne!(again.request_id, asked.request_id);
                assert_ne!(again.header_binding, asked.header_binding);
                next.answer(&again.request_id, yes()).await;
            }
            assert_eq!(stub.got().len(), 1);
        }
    }

    #[tokio::test]
    async fn test_mcp_resume_ignores_stale_state_at_old_approval_key() {
        const OLD: &str = "_mcp_tool_approval_state_mcp_action";
        let stub = StubMcp::text("ok");
        let flow = flow(&stub, json!({}));
        let id = question(&flow.run(json!({})).await).request_id;
        let change = |saved: &mut Value| saved["state"][OLD] = json!({"poison": true});
        let next = flow.restored(flow.workflow.clone(), change, &id, yes());
        let (_, ran) = next.await;
        assert_eq!(Value::Object(stub.one().arguments), json!({"q": "real"}));
        assert!(ran.keys.iter().any(|key| key == OLD));
    }

    #[tokio::test]
    async fn test_fresh_mcp_executor_resume_works() {
        let stub = StubMcp::text("ok");
        let first = flow(&stub, json!({}));
        let id = question(&first.run(json!({})).await).request_id;
        let fresh = flow(&stub, json!({})).workflow;
        first.restored(fresh, |_| {}, &id, yes()).await;
        assert_eq!(Value::Object(stub.one().arguments), json!({"q": "real"}));
    }

    #[tokio::test]
    async fn test_request_payload_carries_connection_name() {
        let fields = json!({"connection": {"name": "conn-from-action"}});
        let ran = flow(&StubMcp::text("ok"), fields).run(json!({})).await;
        let name = question(&ran).connection_name;
        assert_eq!(name.as_deref(), Some("conn-from-action"));
    }

    #[tokio::test]
    async fn test_request_payload_pins_conversation_id() {
        let fields = json!({"conversationId": "=Local.target"});
        let ran = flow(&StubMcp::text("ok"), fields).run(json!({})).await;
        let id = question(&ran).conversation_id;
        assert_eq!(id.as_deref(), Some("conv-original"));
    }

    #[tokio::test]
    async fn test_resume_routes_output_to_pinned_conversation_not_mutated_state() {
        let stub = StubMcp::text("approved-output");
        let flow = flow(&stub, json!({"conversationId": "=Local.target"}));
        let id = question(&flow.run(json!({})).await).request_id;
        let change = |saved: &mut Value| {
            saved["state"][STATE]["Local"]["target"] = "conv-mutated".into();
        };
        let next = flow.restored(flow.workflow.clone(), change, &id, yes());
        let (_, ran) = next.await;
        let conversations = ran.get("System.conversations");
        let messages = conversations["conv-original"]["messages"].as_array();
        assert_eq!(messages.unwrap().len(), 1);
        assert!(conversations.get("conv-mutated").is_none());
    }

    #[tokio::test]
    async fn test_resume_handles_legacy_request_without_new_fields() {
        let stub = StubMcp::text("ok");
        let flow = flow(&stub, json!({}));
        let id = question(&flow.run(json!({})).await).request_id;
        let change = |saved: &mut Value| {
            let asked = asked(saved, &id).as_object_mut().unwrap();
            for name in ["connection_name", "conversation_id", "header_binding"] {
                asked.remove(name).unwrap();
            }
        };
        let next = flow.restored(flow.workflow.clone(), change, &id, yes());
        next.await;
        assert_eq!(stub.one().connection_name, None);
    }
}
