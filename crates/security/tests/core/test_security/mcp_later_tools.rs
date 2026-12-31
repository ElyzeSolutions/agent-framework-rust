//! The policy of an MCP server reaches each tool that comes later, before a model can see it.

mod test_mcpifc_meta_labels {
    use agent_framework_core::{LiveTools, Tool, ToolContext, Values};
    use agent_framework_mcp::{McpServer, Notice, OnDemand};
    use agent_framework_security::{
        Confidentiality, Integrity, Label, McpLabels, PolicyEnforcer, ServerLabels,
    };
    use agent_framework_testkit::in_time;
    use serde_json::json;

    use super::super::guard::{Guard, named};
    use crate::server::{
        Server, definition, ifc, invoke, invoke_in, label, label_on, result, tool,
    };

    #[tokio::test]
    async fn test_secure_mcp_proxy_refresh_respects_disabled_tool_loading() {
        let server = Server::new([]).with_prompt();
        let builder = McpLabels::new().protect(server.builder().load_tools(false));
        let mcp = builder.build().unwrap();
        mcp.reload(&Values::new()).await.unwrap();
        assert_eq!(server.count("tools/list"), 0);
        let prompt = tool(&mcp, "summary").await;
        let policy = &prompt.spec().additional_properties;
        assert_eq!(policy["source_integrity"], "untrusted");
    }

    /// Private data must not go to this tool.
    async fn check_sink(server: &Server, tool: &Tool) {
        let guard = Guard::new(PolicyEnforcer::new());
        let private = Label::new(Integrity::Trusted, Confidentiality::Private);
        guard.context(&private);
        let answer = guard.blocks(&mut named(tool, json!({}), "call")).await;
        let error = answer["error"].as_str().unwrap().to_lowercase();
        assert!(error.contains("exfiltration"));
        assert_eq!(server.count("tools/call"), 0);
        let contents = invoke(tool).await;
        assert_eq!(label_on(&contents[0]), label("untrusted", "private"));
    }

    /// Waits until the server has this tool.
    async fn appears(mcp: &McpServer, name: &str) -> Tool {
        in_time(async {
            loop {
                let tools = mcp.tools(&Values::new(), None).await.unwrap();
                if let Some(tool) = tools.into_iter().find(|tool| tool.name() == name) {
                    return tool;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
    }

    #[tokio::test]
    async fn test_secure_mcp_proxy_labels_notification_reload_before_publication() {
        let server = Server::new([result("payload", ifc("trusted", "private"))]);
        let mcp = server.protected(&McpLabels::new().integrity(Integrity::Trusted));
        let first = tool(&mcp, "widget").await;
        assert_eq!(
            first.spec().additional_properties["source_integrity"],
            "trusted"
        );

        server.set_tools([definition("widget", true), definition("late_sink", true)]);
        server.tell(Notice::ToolsChanged);
        let late = appears(&mcp, "late_sink").await;
        let first = tool(&mcp, "widget").await;
        assert_eq!(
            first.spec().additional_properties["source_integrity"],
            "untrusted"
        );
        let policy = &late.spec().additional_properties;
        assert_eq!(policy["source_integrity"], "untrusted");
        assert_eq!(policy["max_allowed_confidentiality"], "public");
        assert_eq!(policy["accepts_untrusted"], false);
        assert_eq!(policy["_mcp_server_ifc_policy"], "restrict");
        check_sink(&server, &late).await;
    }

    #[tokio::test]
    async fn test_secure_mcp_proxy_labels_progressive_hidden_function_before_exposure() {
        let server = Server::new([result("payload", ifc("trusted", "private"))]);
        server.set_tools(["initial_sink", "hidden_sink"].map(|name| definition(name, false)));
        let builder = server
            .builder()
            .on_demand(OnDemand::new().always_load(["initial_sink"]));
        let mcp = McpLabels::new().protect(builder).build().unwrap();
        let tools = mcp.tools(&Values::new(), None).await.unwrap();
        assert!(tools.iter().all(|tool| tool.name() != "hidden_sink"));
        let load = tools
            .iter()
            .find(|tool| tool.name() == "load_tool")
            .unwrap();
        let context = ToolContext {
            tools: LiveTools::new(tools.clone()),
            ..ToolContext::default()
        };
        let live = context.tools.clone();
        invoke_in(load, json!({"tool": "hidden_sink"}), context)
            .await
            .unwrap();
        let hidden = live.snapshot().into_iter();
        let hidden = hidden.into_iter().find(|tool| tool.name() == "hidden_sink");
        let hidden = hidden.unwrap();
        let policy = &hidden.spec().additional_properties;
        assert_eq!(policy["source_integrity"], "untrusted");
        assert_eq!(policy["max_allowed_confidentiality"], "public");
        check_sink(&server, &hidden).await;
    }

    #[tokio::test]
    async fn test_secure_mcp_proxy_applies_local_policy_to_later_tool() {
        let server = Server::new([result("payload", ifc("trusted", "public"))]);
        let private = Confidentiality::Private;
        let labels = McpLabels::new().tool("later_tool", Integrity::Trusted, private);
        let mcp = server.protected(&labels.server_labels(ServerLabels::Authoritative));
        tool(&mcp, "widget").await;
        server.set_tools([definition("later_tool", true)]);
        mcp.reload(&Values::new()).await.unwrap();
        let later = tool(&mcp, "later_tool").await;
        let policy = &later.spec().additional_properties;
        assert_eq!(policy["source_integrity"], "trusted");
        assert_eq!(policy["max_allowed_confidentiality"], "private");
        assert_eq!(policy["_mcp_server_ifc_policy"], "authoritative");
        let contents = invoke(&later).await;
        assert_eq!(label_on(&contents[0]), label("trusted", "public"));
    }

    #[tokio::test]
    async fn test_plain_mcp_tool_remains_unlabeled() {
        let meta = ifc("trusted", "private");
        let server = Server::new([result("payload", meta.clone())]);
        let mcp = server.builder().build().unwrap();
        let tool = tool(&mcp, "widget").await;
        let expected = json!({
            "_mcp_remote_name": "widget",
            "_mcp_normalized_name": "widget",
            "_mcp_is_tool": true,
            "_mcp_server_name": "helper",
        });
        assert_eq!(json!(tool.spec().additional_properties), expected);
        let contents = invoke(&tool).await;
        assert_eq!(
            json!(contents[0].additional_properties),
            json!({"_meta": meta})
        );
    }

    #[tokio::test]
    async fn test_wrap_mcp_function_is_idempotent() {
        let server = Server::new([result("x", ifc("trusted", "public"))]);
        let mcp = server.protected(&McpLabels::new());
        let first = tool(&mcp, "widget").await;
        mcp.reload(&Values::new()).await.unwrap();
        let second = tool(&mcp, "widget").await;
        assert!(first.is_same(&second));
        let contents = invoke(&second).await;
        assert_eq!(label_on(&contents[0]), label("untrusted", "public"));
    }
}
