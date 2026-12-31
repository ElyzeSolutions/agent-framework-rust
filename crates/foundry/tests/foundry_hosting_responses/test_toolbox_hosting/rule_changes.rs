//! A rule that changes while a program still has the old tool.

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Session, Tool, Values};
use agent_framework_foundry::FoundryToolbox;
use agent_framework_mcp::OnDemand;
use agent_framework_testkit::in_time;
use futures_util::poll;
use serde_json::json;

use crate::support::{DOCS, call, docs, echo, named, refusal, with_prompts};
use crate::toolboxes::{Remote, invoke, of, ruled, rules};

const CHANGED: &str = "approval policy";

fn ann() -> Values {
    of("ann", "shared")
}

fn calls(remote: &Remote) -> usize {
    remote.http.calls("tools/call").len()
}

/// The only tool of the toolbox.
async fn tool(toolbox: &FoundryToolbox) -> Tool {
    let tools = toolbox.tools(&ann(), None).await.unwrap();
    named(&tools, DOCS)
}

/// A server whose tool runs without an approval, and this tool.
async fn exempt() -> (Remote, FoundryToolbox, Tool) {
    let remote = Remote::start().await;
    remote.set_tools([docs("never")]);
    let toolbox = remote.toolbox();
    let tool = tool(&toolbox).await;
    assert!(!tool.spec().needs_approval);
    (remote, toolbox, tool)
}

#[tokio::test]
async fn test_invalid_policy_reconnect_revokes_retained_exemption() {
    let (remote, toolbox, old) = exempt().await;
    remote.set_tools([docs(json!(null))]);
    toolbox.close().await;
    let error = toolbox.tools(&ann(), None).await.unwrap_err();
    assert!(error.message().contains("require_approval"), "{error}");
    let text = refusal(&old, &ann()).await;
    assert!(text.contains("require_approval"), "{text}");
    remote.set_tools([docs("always")]);
    let text = refusal(&old, &ann()).await;
    assert!(text.contains(CHANGED), "{text}");
    assert!(tool(&toolbox).await.spec().needs_approval);
    assert_eq!(calls(&remote), 0);
}

#[tokio::test]
async fn test_invalid_policy_during_principal_rebind_does_not_restore_cached_exemption() {
    let (remote, toolbox, _) = exempt().await;
    remote.set_tools([docs(json!(null))]);
    let error = call(&toolbox, DOCS, &of("ben", "shared")).await;
    let error = error.unwrap_err();
    assert!(error.message().contains("require_approval"), "{error}");
    assert_eq!(calls(&remote), 0);
    remote.set_tools([docs("always")]);
    let of_ben = toolbox.tools(&of("ben", "shared"), None).await.unwrap();
    assert_eq!(rules(&of_ben), [(DOCS, true)]);
}

#[tokio::test]
async fn test_metadata_refresh_is_atomic_and_updates_retained_functions() {
    let (remote, toolbox, old) = exempt().await;
    // The first page is right, and the second one is wrong.
    remote.answer("tools/list", |request| {
        let is_first = request.body["params"]["cursor"].is_null();
        request.result(if is_first {
            json!({"tools": [docs("always")], "nextCursor": "1"})
        } else {
            json!({"tools": [ruled("learn___invalid", json!(null))]})
        })
    });
    let error = toolbox.reload(&ann()).await.unwrap_err();
    assert!(error.message().contains("require_approval"), "{error}");
    refusal(&old, &ann()).await;
    call(&toolbox, DOCS, &ann()).await.unwrap_err();
    assert_eq!(calls(&remote), 0);

    remote.repair();
    remote.set_tools([docs("always")]);
    toolbox.reload(&ann()).await.unwrap();
    assert!(refusal(&old, &ann()).await.contains(CHANGED));
    assert!(tool(&toolbox).await.spec().needs_approval);

    remote.set_tools([docs("never")]);
    toolbox.close().await;
    assert!(!tool(&toolbox).await.spec().needs_approval);
    invoke(&old, &ann()).await.unwrap();
    assert_eq!(remote.http.calls("initialize").len(), 2);

    let mut plain = docs("never");
    plain.as_object_mut().unwrap().remove("_meta");
    remote.set_tools([plain]);
    toolbox.reload(&ann()).await.unwrap();
    assert!(tool(&toolbox).await.spec().needs_approval);
    assert!(refusal(&old, &ann()).await.contains(CHANGED));
}

#[tokio::test]
async fn test_failed_tool_discovery_invalidates_only_tool_approval_exemptions() {
    for way in ["error", "status", "dropped"] {
        let remote = Remote::start().await;
        echo(&remote);
        remote.set_tools([docs("never")]);
        let toolbox = with_prompts(&remote);
        let tools = toolbox.tools(&ann(), None).await.unwrap();
        let (old, prompt) = (named(&tools, DOCS), named(&tools, "request-prompt"));
        match way {
            "error" => remote.fail("tools/list", -32000, "tools/list failed"),
            "status" => remote.answer("tools/list", |_| crate::mcp_http::Response::status(500)),
            _ => remote.set_tools([docs("always")]),
        }
        if way == "dropped" {
            let values = ann();
            let mut load = Box::pin(toolbox.reload(&values));
            assert!(poll!(&mut load).is_pending());
        } else {
            toolbox.reload(&ann()).await.unwrap_err();
        }
        refusal(&old, &ann()).await;
        assert_eq!(calls(&remote), 0, "{way}");
        invoke(&prompt, &ann()).await.unwrap();
    }
}

#[tokio::test]
async fn test_queued_tool_invocation_checks_policy_after_failed_refresh() {
    let (remote, toolbox, old) = exempt().await;
    remote.fail("tools/list", -32000, "tools/list failed");
    let gate = remote.hold("tools/list");
    let values = ann();
    let refresh = toolbox.reload(&values);
    let queued = async {
        gate.arrival().await;
        let queued = refusal(&old, &values);
        let release = async {
            tokio::task::yield_now().await;
            assert_eq!(calls(&remote), 0);
            gate.open();
        };
        tokio::join!(queued, release).0
    };
    let (refresh, text) = in_time(async { tokio::join!(refresh, queued) }).await;
    let error = refresh.unwrap_err();
    for text in [error.message(), &text] {
        assert!(text.contains("tools/list failed"), "{text}");
    }
    assert_eq!(calls(&remote), 0);
}

#[tokio::test]
async fn test_failed_connect_discovery_invalidates_restored_tool_exemption_only() {
    let remote = Remote::start().await;
    echo(&remote);
    remote.set_tools([docs("never")]);
    let toolbox = with_prompts(&remote);
    let tools = toolbox.tools(&ann(), None).await.unwrap();
    let (old, prompt) = (named(&tools, DOCS), named(&tools, "request-prompt"));
    toolbox.close().await;
    remote.fail("tools/list", -32000, "tools/list failed");
    toolbox.connect(&ann()).await.unwrap_err();
    let text = refusal(&old, &ann()).await;
    assert!(text.contains("tools/list failed"), "{text}");
    assert_eq!(calls(&remote), 0);
    invoke(&prompt, &ann()).await.unwrap();
}

/// A toolbox whose model loads the tools that it needs.
fn on_demand(remote: &Remote) -> FoundryToolbox {
    let toolbox = remote.builder();
    let toolbox = toolbox.server(|server| server.on_demand(OnDemand::new()).load_prompts(true));
    toolbox.build().unwrap()
}

#[tokio::test]
async fn test_progressive_helpers_keep_approval_modes_after_failed_refresh_and_rebind() {
    let remote = Remote::start().await;
    remote.set_tools([docs("never")]);
    let toolbox = remote.builder();
    let toolbox = toolbox.server(|server| server.on_demand(OnDemand::new()));
    let toolbox = toolbox.build().unwrap();
    let helpers = ["list_mcp_tools", "load_tool", "unload_tool"].map(|name| (name, false));
    let tools = toolbox.tools(&ann(), None).await.unwrap();
    assert_eq!(rules(&tools), helpers);
    remote.fail("tools/list", -32000, "tools/list failed");
    toolbox.reload(&ann()).await.unwrap_err();
    remote.repair();
    for values in [ann(), of("ben", "shared")] {
        call(&toolbox, DOCS, &values).await.unwrap();
        let tools = toolbox.tools(&values, None).await.unwrap();
        assert_eq!(rules(&tools), helpers);
    }
}

#[tokio::test]
async fn test_reconnect_restores_approval_modes_when_prompt_discovery_fails() {
    for (before, after) in [("always", "never"), ("never", "always")] {
        let remote = Remote::start().await;
        echo(&remote);
        remote.set_tools([docs(before)]);
        let toolbox = with_prompts(&remote);
        let old = tool(&toolbox).await;
        assert_eq!(old.spec().needs_approval, before == "always");
        toolbox.close().await;
        remote.set_tools([docs(after)]);
        remote.fail("prompts/list", -32603, "Broken prompts");
        toolbox.tools(&ann(), None).await.unwrap_err();
        echo(&remote);
        let new = tool(&toolbox).await;
        assert_eq!(new.spec().needs_approval, after == "always");
        assert_eq!(remote.http.calls("initialize").len(), 2);
    }
}

#[tokio::test]
async fn test_reconnect_restores_progressive_tools_when_prompt_discovery_fails() {
    let remote = Remote::start().await;
    echo(&remote);
    let (removed, kept) = ("learn___removed", "learn___kept");
    let tool = |name| ruled(name, "always".into());
    remote.set_tools([tool(removed), tool(kept)]);
    let toolbox = on_demand(&remote);
    let session = Session::new();
    let names = async || {
        let tools = toolbox.tools(&ann(), Some(&session)).await?;
        let tools = tools.iter().map(|tool| tool.name().to_owned());
        let learned = tools.filter(|name| name.starts_with("learn"));
        Ok::<_, agent_framework_core::types::Error>(learned.collect::<Vec<_>>())
    };
    let tools = toolbox.tools(&ann(), Some(&session)).await.unwrap();
    load(&named(&tools, "load_tool"), &session, &[removed, kept]).await;
    assert_eq!(names().await.unwrap(), [removed, kept]);

    toolbox.close().await;
    remote.set_tools([tool(kept)]);
    remote.fail("prompts/list", -32603, "Broken prompts");
    names().await.unwrap_err();
    echo(&remote);
    assert_eq!(names().await.unwrap(), [kept]);
}

/// Loads these tools as the model does.
async fn load(loader: &Tool, session: &Session, names: &[&str]) {
    use agent_framework_core::{ToolContext, ToolRunner};
    let ToolRunner::Local(body) = loader.runner() else {
        panic!("the tool does not run here");
    };
    let context = ToolContext {
        values: ann(),
        session: Some(session.clone()),
        ..ToolContext::default()
    };
    let arguments: JsonMap = json!({"tool": names}).as_object().unwrap().clone();
    in_time(body.call(arguments, context)).await.unwrap();
}
