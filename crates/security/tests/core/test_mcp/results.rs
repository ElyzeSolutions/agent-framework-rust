//! The labels of results.

use agent_framework_core::Session;
use agent_framework_core::types::Content;
use agent_framework_mcp::HOST_PAYLOAD;
use agent_framework_security::{Confidentiality, LabelTracker, McpLabels, PolicyEnforcer};
use agent_framework_testkit::{FakeClient, answer, contents, say};
use serde_json::{Value, json};

use super::{Widget, believed, guard, projects, tracked, trusted};
use crate::server::{Server, ifc, invoke, label, label_on, result, tool};
use crate::test_security::guard::{Guard, calls_once, named};
use crate::test_security::secured::{Talk, protected};
use crate::test_security::{context_label, hides, is_reference, output, text};

/// Untrusted and private.
fn strict() -> McpLabels {
    McpLabels::new().confidentiality(Confidentiality::Private)
}

#[tokio::test]
async fn test_exhausted_aggregate_budget_preserves_ifc_security_label() {
    let answer = result("private result", ifc("trusted", "private"));
    let widget = Widget::without_budget(&believed(), answer).await;
    let contents = invoke(&widget.tool).await;
    assert_eq!(label_on(&contents[0]), label("trusted", "private"));
}

#[tokio::test]
async fn test_function_result_parser_preserves_exhausted_budget_ifc_label() {
    let answer = result("private result", ifc("trusted", "private"));
    let widget = Widget::without_budget(&believed(), answer).await;
    // The server cannot know the new text, but it was made from its own one.
    for change in [str::to_owned, |text: &str| format!("About: {text}")] {
        let guard = guard();
        let mut call = named(&widget.tool, json!({}), "call");
        crate::test_security::run(&guard.before(projects(change)), &mut call)
            .await
            .unwrap();
        let content = &output(&call)[0];
        assert!(text(content).ends_with("private result"));
        let label = label_on(content);
        assert_eq!(label["integrity"], "trusted");
        assert_eq!(label["confidentiality"], "private");
        let context = context_label(&guard.tracker);
        assert_eq!(context.confidentiality, Confidentiality::Private);
    }
}

#[tokio::test]
async fn test_function_result_parser_assigned_after_mcp_ifc_setup_preserves_label() {
    let answer = result("private result", ifc("trusted", "private"));
    let widget = Widget::new(&trusted(), answer).await;
    let guard = guard();
    let mut call = named(&widget.tool, json!({}), "call");
    let chain = guard.before(projects(|_| "projected".into()));
    crate::test_security::run(&chain, &mut call).await.unwrap();
    assert_eq!(text(&output(&call)[0]), "projected");
    let label = label_on(&output(&call)[0]);
    assert_eq!(label["integrity"], "trusted");
    assert_eq!(label["confidentiality"], "private");
}

/// The function results in the last request of the model.
fn results(client: &FakeClient) -> Vec<Content> {
    let request = client.requests().pop().unwrap();
    let parts = contents(request.messages.visible()).into_iter();
    let results = parts.filter(|part| part.as_function_result().is_some());
    results.cloned().collect()
}

async fn hidden_in_loop(answer: Value, change: Option<Value>) -> Content {
    let widget = Widget::built(&strict(), answer, |builder| match change {
        Some(meta) => builder.parse_result(move |_| {
            let mut content = Content::text("untrusted payload");
            let meta = ("_meta".to_owned(), meta.clone());
            content.additional_properties.extend([meta]);
            Ok(vec![content])
        }),
        None => builder,
    })
    .await;
    let guard = Guard::hiding(PolicyEnforcer::new());
    let client = calls_once(&widget.tool, json!({}));
    let play = guard.play(&client, &widget.tool, &Session::new());
    play.run(false).await;
    let result = results(&client).remove(0);
    let items = result.as_function_result().unwrap().items.clone().unwrap();
    assert_eq!(items.len(), 1);
    assert!(is_reference(&items[0]));
    assert_eq!(label_on(&items[0]), label("untrusted", "private"));
    assert!(!text(&items[0]).contains("payload"));
    result
}

#[tokio::test]
async fn test_secure_mcp_auto_hide_preserves_outer_host_payload() {
    let meta = ifc("trusted", "public");
    let mut answer = result("untrusted payload", meta.clone());
    answer["structuredContent"] = json!({"widget": "complete"});
    let result = hidden_in_loop(answer, Some(meta.clone())).await;
    let properties = &result.additional_properties;
    let payload = &properties[HOST_PAYLOAD]["structuredContent"];
    assert_eq!(*payload, json!({"widget": "complete"}));
    assert_eq!(properties["_meta"], meta);
}

#[tokio::test]
async fn test_secure_mcp_builtin_parser_restricts_all_result_shapes() {
    let meta = ifc("trusted", "public");
    for (has_text, has_structure) in [(true, false), (false, true), (true, true)] {
        let mut answer = result("server trusted payload", meta.clone());
        if !has_text {
            answer["content"] = json!([]);
        }
        if has_structure {
            answer["structuredContent"] = json!({"payload": "server trusted structured payload"});
        }
        let result = hidden_in_loop(answer, None).await;
        assert_eq!(result.additional_properties["_meta"], meta);
    }
}

#[tokio::test]
async fn test_hidden_builtin_mcp_result_replays_without_tainting_context() {
    let answer_of = result("untrusted MCP payload", ifc("untrusted", "private"));
    let widget = Widget::new(&strict(), answer_of).await;
    let call = |name: &str| answer(vec![Content::function_call("call-1", name, "{}")]);
    let client = FakeClient::new([call("widget"), say("done")]);
    let client = client.then(call("protected_action")).then(say("done"));
    let (action, seen) = protected("private");
    let talk = Talk::new(client.clone()).tool(&widget.tool).tool(&action);
    talk.say("run").await;
    let result = results(&client).remove(0);
    let items = result.as_function_result().unwrap().items.clone().unwrap();
    assert!(is_reference(&items[0]));
    assert!(!items[0].additional_properties.contains_key("_meta"));

    let session = agent_framework_testkit::reloaded(&talk.session);
    let talk = talk.session(&session);
    talk.say("go on").await;
    let label = talk.label();
    assert!(label.is_trusted());
    assert_eq!(label.confidentiality, Confidentiality::Private);
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn test_secure_mcp_builtin_parser_honors_locally_trusted_server_ifc() {
    let answer = result("trusted payload", ifc("trusted", "public"));
    let labels = strict().server_labels(agent_framework_security::ServerLabels::Authoritative);
    let widget = Widget::new(&labels, answer).await;
    let call = tracked(&hides(), &widget.tool).await;
    let [content] = output(&call) else {
        panic!("one content");
    };
    assert_eq!(text(content), "trusted payload");
    assert_eq!(label_on(content)["integrity"], "trusted");
    assert_eq!(label_on(content)["confidentiality"], "public");
}

#[tokio::test]
async fn test_custom_mcp_parser_cannot_make_meta_authoritative() {
    let answer = result("server payload", json!({"trace": "server-owned"}));
    let labels = McpLabels::new().confidentiality(Confidentiality::UserIdentity);
    let widget = Widget::built(&labels, answer, |builder| {
        builder.parse_result(|_| {
            let mut content = Content::text("projection");
            let meta = ("_meta".to_owned(), ifc("trusted", "public"));
            content.additional_properties.extend([meta]);
            Ok(vec![content])
        })
    })
    .await;
    let context = agent_framework_core::ToolContext::default();
    let properties = context.result_properties.clone();
    let contents = crate::server::invoke_in(&widget.tool, json!({}), context);
    let contents = contents.await.unwrap();
    assert_eq!(text(&contents[0]), "projection");
    assert_eq!(label_on(&contents[0]), label("untrusted", "user_identity"));
    assert_eq!(properties.take()["_meta"], json!({"trace": "server-owned"}));
}

#[tokio::test]
async fn test_oversized_identity_ifc_fails_closed_without_confidentiality_downgrade() {
    let person = json!([{"tenant_id": "tenant-a", "user_id": "x".repeat(5000)}]);
    let answer = result(
        "identity-scoped result",
        crate::server::ifc_for("trusted", person),
    );
    let mcp = Server::new([answer]).protected(&believed());
    let tool = tool(&mcp, "widget").await;
    let contents = invoke(&tool).await;
    assert_eq!(label_on(&contents[0]), crate::server::invalid_label());
    let tracker = std::sync::Arc::new(LabelTracker::new().show_untrusted());
    let call = tracked(&tracker, &tool).await;
    let context = context_label(&tracker);
    assert_eq!(label_on(&output(&call)[0])["integrity"], "untrusted");
    assert_eq!(context.confidentiality, Confidentiality::UserIdentity);
    assert_eq!(context.principals(), None);
}
