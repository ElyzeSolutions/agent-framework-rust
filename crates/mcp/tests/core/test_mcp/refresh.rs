//! A list of tools that loads again.

use std::num::NonZeroU32;

use agent_framework_core::{Session, Values};
use agent_framework_mcp::{ApprovalLists, McpError, Notice, OnDemand};
use serde_json::{Value, json};

use super::{failure, reload, remote, settle, tools};
use crate::support::fake::{FakeServer, prompt, tool, tool_with};
use crate::support::record::Recorder;
use crate::support::{context, find, names, run, run_with, text};

fn query_schema() -> Value {
    json!({"type": "object", "properties": {"query": {"type": "string"}}})
}

fn limit_schema() -> Value {
    json!({"type": "object", "properties": {"limit": {"type": "integer"}}})
}

fn described(name: &str, description: &str, schema: Value) -> Value {
    json!({"name": name, "description": description, "inputSchema": schema})
}

#[tokio::test(start_paused = true)]
async fn test_ambiguous_policy_reload_preserves_previous_discovery() {
    for shows_text in [true, false] {
        for [first, second] in [["search", "docs_search"], ["docs_search", "search"]] {
            let mut original = tool_with(first, query_schema());
            original["_meta"] = json!({"original": true});
            let fake = FakeServer::new().with_tools([original.clone()]);
            let builder = fake.builder().tool_name_prefix("docs");
            let builder = builder.approval(ApprovalLists::new().always(["docs_search"]));
            let server = builder.traces_sensitive_data(shows_text).build().unwrap();
            let before = tools(&server).await;
            let known = remote(&server).await;

            let (recorder, _guard) = Recorder::start();
            let pages = vec![vec![original, tool("extra")], vec![tool(second)]];
            fake.set_pages("tools/list", pages);
            fake.tell(Notice::ToolsChanged);
            settle().await;

            let warnings = recorder.warnings();
            assert_eq!(warnings.len(), 1, "{warnings:?}");
            let has_detail = warnings[0].contains("configuration name 'docs_search' is ambiguous");
            assert_eq!(has_detail, shows_text, "{warnings:?}");
            let after = tools(&server).await;
            assert_eq!(after.len(), 1);
            assert!(after[0].is_same(&before[0]));
            assert_eq!(remote(&server).await, known);
        }
    }
}

#[tokio::test]
async fn test_tool_refresh_replaces_snapshot_and_preserves_other_functions() {
    for is_empty in [false, true] {
        let keep = |version: u32, open_world: bool| {
            let mut keep = tool_with("keep", query_schema());
            keep["annotations"] = json!({"readOnlyHint": true, "openWorldHint": open_world});
            keep["_meta"] = json!({"version": version});
            keep
        };
        let mut only_task = tool("removed");
        only_task["execution"] = json!({"taskSupport": "required"});
        let fake = FakeServer::new().with_tools([keep(1, false), only_task]);
        fake.set_prompts([prompt("summary")]);
        let server = fake.builder().tool_name_prefix("docs").build().unwrap();
        let before = tools(&server).await;
        assert_eq!(names(&before), ["docs_keep", "docs_summary"]);

        let second = if is_empty {
            vec![]
        } else {
            vec![keep(2, true)]
        };
        fake.set_pages("tools/list", vec![vec![], second]);
        let after = reload(&server).await.unwrap();

        assert!(find(&after, "docs_summary").is_same(find(&before, "docs_summary")));
        if is_empty {
            assert_eq!(names(&after), ["docs_summary"]);
        } else {
            assert_eq!(names(&after), ["docs_keep", "docs_summary"]);
            assert!(after[0].is_same(&before[0]));
            let kept = &remote(&server).await[0];
            assert_eq!(kept.meta().unwrap()["version"], 2);
            assert_eq!(kept.annotations().unwrap()["openWorldHint"], true);
        }
    }
}

#[tokio::test]
async fn test_tool_refresh_updates_retained_function_metadata() {
    let new_schema = json!({
        "type": "object",
        "properties": {"query": {"type": "string"}, "limit": {"type": "integer"}},
        "required": ["limit"],
    });
    for (new_text, has_new_schema) in [(true, false), (false, true), (true, true)] {
        let fake = FakeServer::new();
        fake.set_tools([described("search", "Old", query_schema())]);
        // The program changes the tool. What the server did not change must stay so.
        let builder = fake.builder().adapt(|_, tool| {
            let tool = tool.needs_approval().max_calls(NonZeroU32::new(5).unwrap());
            tool.with_property("local", true)
        });
        let server = builder.build().unwrap();
        tools(&server).await;

        let text = if new_text { "New" } else { "Old" };
        let schema = if has_new_schema {
            new_schema.clone()
        } else {
            query_schema()
        };
        fake.set_tools([described("search", text, schema.clone())]);
        let list = reload(&server).await.unwrap();

        let spec = list[0].spec();
        assert_eq!(spec.description, text);
        assert_eq!(*spec.parameters, schema);
        assert!(spec.needs_approval);
        assert_eq!(spec.max_calls, Some(5));
        assert_eq!(spec.additional_properties["local"], true);
        if has_new_schema {
            run(&list[0], json!({"query": "q", "limit": 4}))
                .await
                .unwrap();
            let call = fake.last("tools/call");
            assert_eq!(call["arguments"], json!({"query": "q", "limit": 4}));
        }
    }
}

#[tokio::test]
async fn test_tool_refresh_distinguishes_boolean_and_numeric_schema_values() {
    let schema = |value: Value| {
        let kind = if value.is_boolean() {
            "boolean"
        } else {
            "integer"
        };
        json!({"type": "object", "properties": {"value": {"type": kind, "enum": [value]}}})
    };
    let fake = FakeServer::new().with_tools([tool_with("convert", schema(json!(1)))]);
    let server = fake.server();
    tools(&server).await;
    for value in [true, false] {
        fake.set_tools([tool_with("convert", schema(json!(value)))]);
        let list = reload(&server).await.unwrap();
        assert_eq!(
            list[0].spec().parameters["properties"]["value"]["enum"],
            json!([value])
        );
    }
}

#[tokio::test]
async fn test_unchanged_tool_refresh_preserves_local_schema_customization() {
    let fake = FakeServer::new().with_tools([tool("search")]);
    let local = json!({"type": "object", "properties": {"local": {"type": "string"}}});
    let schema = local.clone();
    let builder = fake.builder().adapt(move |_, tool| {
        let schema = schema.clone();
        tool.change(move |spec| spec.parameters = schema.into())
    });
    let server = builder.build().unwrap();
    let before = tools(&server).await;
    let after = reload(&server).await.unwrap();
    assert!(after[0].is_same(&before[0]));
    assert_eq!(*after[0].spec().parameters, local);
}

/// Makes the second page of the next list fail.
fn fail_second_page(fake: &FakeServer, first: Value) {
    fake.next(
        "tools/list",
        Ok(json!({"tools": [first], "nextCursor": "next"})),
    );
    fake.next("tools/list", Err(McpError::Other("refresh failed".into())));
}

#[tokio::test]
async fn test_failed_tool_refresh_preserves_previous_definition() {
    let fake = FakeServer::new().with_tools([described("search", "Old", query_schema())]);
    let server = fake.server();
    let before = tools(&server).await;
    fail_second_page(&fake, described("search", "New", limit_schema()));
    let error = failure(reload(&server).await);
    assert!(error.contains("refresh failed"), "{error}");

    let after = tools(&server).await;
    assert!(after[0].is_same(&before[0]));
    assert_eq!(after[0].spec().description, "Old");
    assert!(remote(&server).await[0].argument_names().contains("query"));
}

#[tokio::test(start_paused = true)]
async fn test_tool_refresh_updates_callable_approval_policy_with_metadata() {
    let schema = || json!({"type": "object"});
    let fake = FakeServer::new().with_tools([described("search", "Old", schema())]);
    let approval = agent_framework_mcp::ApprovalRule::decide(|tool| tool.description() == "New");
    let server = fake.builder().approval(approval).build().unwrap();
    assert!(!tools(&server).await[0].spec().needs_approval);

    fake.set_tools([described("search", "New", schema())]);
    fake.tell(Notice::ToolsChanged);
    settle().await;

    let list = tools(&server).await;
    assert_eq!(list[0].spec().description, "New");
    assert!(list[0].spec().needs_approval);
}

#[tokio::test]
async fn test_failed_connect_restores_refreshed_tool_metadata() {
    let fake = FakeServer::new().with_tools([described("search", "Old", query_schema())]);
    let server = fake.server();
    let before = tools(&server).await;
    server.close().await;

    // The tools load, and then the prompts fail.
    fake.set_tools([described("search", "New", limit_schema())]);
    fake.next(
        "prompts/list",
        Err(McpError::Other("prompt discovery failed".into())),
    );
    let error = failure(server.connect(&Values::new()).await);
    assert!(error.contains("prompt discovery failed"), "{error}");

    let known = &remote(&server).await[0];
    assert_eq!(known.description(), "Old");
    assert!(known.argument_names().contains("query"));
    // A run that has the tool still uses the old definition.
    run(&before[0], json!({"query": "q", "limit": 4}))
        .await
        .unwrap();
    assert_eq!(fake.last("tools/call")["arguments"], json!({"query": "q"}));
}

#[tokio::test]
async fn test_failed_tool_refresh_preserves_previous_annotation_snapshot() {
    let with_hint = |open_world: bool| {
        let mut search = tool("search");
        search["annotations"] = json!({"readOnlyHint": true, "openWorldHint": open_world});
        search
    };
    let fake = FakeServer::new().with_tools([with_hint(false)]);
    let server = fake.server();
    tools(&server).await;
    fail_second_page(&fake, with_hint(true));
    failure(reload(&server).await);
    assert_eq!(
        remote(&server).await[0].annotations().unwrap()["openWorldHint"],
        false
    );
}

#[tokio::test]
async fn test_load_tools_skips_only_task_required_tools() {
    let with_tasks = |name: &str, support: &str, schema: Value| {
        let mut tool = tool_with(name, schema);
        tool["execution"] = json!({"taskSupport": support});
        tool
    };
    let empty = || json!({"type": "object", "properties": {}});
    let mut required = with_tasks("required", "required", query_schema());
    required["_meta"] = json!({"must-not-leak": true});
    let mut optional = with_tasks("optional", "optional", query_schema());
    optional["_meta"] = json!({"mode": "optional"});
    let forbidden = with_tasks("forbidden", "forbidden", empty());
    let fake = FakeServer::new();
    fake.set_tools([required, optional, forbidden, tool("ordinary")]);

    let (recorder, _guard) = Recorder::start();
    let server = fake.server();
    let list = tools(&server).await;
    assert_eq!(names(&list), ["optional", "forbidden", "ordinary"]);
    assert_eq!(remote(&server).await.len(), 3);
    let warnings = recorder.warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("tool=required"), "{warnings:?}");

    let result = run(&list[0], json!({"query": "search term"}))
        .await
        .unwrap();
    assert_eq!(text(&result), "ok");
    let call = fake.last("tools/call");
    assert_eq!(call["name"], "optional");
    assert_eq!(call["arguments"], json!({"query": "search term"}));
    assert_eq!(call["_meta"], json!({"mode": "optional"}));
    for tool in &list[1..] {
        assert_eq!(text(&run(tool, json!({})).await.unwrap()), "ok");
    }
    let calls = fake.seen("tools/call");
    let called: Vec<_> = calls.iter().map(|call| &call.params["name"]).collect();
    assert_eq!(called, ["optional", "forbidden", "ordinary"]);
}

#[tokio::test]
async fn test_tool_refresh_preserves_prompt_when_server_advertises_same_raw_name() {
    let fake = FakeServer::new().with_prompts([prompt("summary")]);
    let server = fake.server();
    let before = tools(&server).await;
    for list in [vec![tool("summary")], vec![]] {
        fake.set_tools(list);
        let after = reload(&server).await.unwrap();
        assert_eq!(after.len(), 1);
        assert!(after[0].is_same(&before[0]));
    }
}

#[tokio::test]
async fn test_tool_refresh_forgets_removed_progressive_tools() {
    for replacement in [None, Some("search-docs")] {
        let fake = FakeServer::new().with_tools([tool("search/docs"), tool("keep")]);
        let builder = fake.builder().tool_name_prefix("docs");
        let server = builder.on_demand(OnDemand::new()).build().unwrap();
        let session = Session::new();
        let values = Values::new();
        let list = server.tools(&values, Some(&session)).await.unwrap();
        let context = context(Values::new(), &session);
        let names_to_load = json!({"tool": ["docs_search-docs", "keep"]});
        run_with(find(&list, "docs_load_tool"), names_to_load, context)
            .await
            .unwrap();
        let list = server.tools(&values, Some(&session)).await.unwrap();
        assert_eq!(names(&list)[3..], ["docs_search-docs", "docs_keep"]);

        let mut next = vec![tool("keep")];
        next.extend(replacement.map(tool));
        let count = next.len();
        fake.set_tools(next);
        server.reload(&values).await.unwrap();
        let list = server.tools(&values, Some(&session)).await.unwrap();
        let expected = [
            "docs_list_mcp_tools",
            "docs_load_tool",
            "docs_unload_tool",
            "docs_keep",
        ];
        assert_eq!(names(&list), expected);
        assert_eq!(remote(&server).await.len(), count);
    }
}
