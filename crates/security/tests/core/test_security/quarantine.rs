//! A model without tools reads hidden contents.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{Session, ToolCall, ToolMode};
use agent_framework_security::{LabelTracker, PolicyEnforcer, SecureAgent};
use agent_framework_testkit::{FakeClient, say};
use serde_json::{Value, json};

use super::guard::within;
use super::secured::{chain, security_tool, sent};
use super::{call, hidden, output, reference, run, track};

/// Asks the isolated model. The answer is the call, and the JSON that the tool gave.
async fn ask(tracker: &Arc<LabelTracker>, arguments: Value) -> (ToolCall, Value) {
    let mut tools = tracker.security_tools().into_iter();
    let tool = tools.find(|tool| tool.name() == "quarantined_llm").unwrap();
    let call = track(tracker, &tool, arguments).await;
    let [item] = output(&call) else {
        panic!("one content");
    };
    assert!(reference(item).variable_id.starts_with("var_"));
    let (content, _) = hidden(tracker, item);
    let answer = serde_json::from_str(content.as_str().unwrap()).unwrap();
    (call, answer)
}

fn with_client(client: &FakeClient) -> Arc<LabelTracker> {
    Arc::new(LabelTracker::new().quarantine_client(Arc::new(client.clone())))
}

/// Each agent asks its own isolated model, also when two agents work at the same time.
#[tokio::test]
async fn test_quarantine_client_uses_its_own_security_config() {
    let clients = [FakeClient::default(), FakeClient::default()];
    let agent = |client: Option<&FakeClient>| {
        let mut tracker = LabelTracker::new();
        if let Some(client) = client {
            tracker = tracker.quarantine_client(Arc::new(client.clone()));
        }
        SecureAgent::new(tracker, PolicyEnforcer::new())
    };
    let ask = async |secure: &SecureAgent, marker: &str| {
        let session = Session::new();
        let label = says("untrusted", "private");
        let data = json!({"record": {"content": marker, "security_label": label}});
        let arguments = json!({"prompt": "Summarize", "labelled_data": data});
        let tool = security_tool(secure, "quarantined_llm");
        let mut call = within(&session, call(&tool, arguments));
        run(&chain(secure), &mut call).await.unwrap();
    };
    let saw = |client: &FakeClient, marker: &str| {
        let requests = client.requests();
        let mut texts = requests.iter().map(sent);
        texts.any(|text| text.contains(marker))
    };
    let [alpha, beta] = &clients;
    let (first, second) = (agent(Some(alpha)), agent(Some(beta)));
    tokio::join!(ask(&first, "ALPHA_MARKER"), ask(&second, "BETA_MARKER"));
    ask(&agent(None), "NO_CLIENT_MARKER").await;
    ask(&first, "ALPHA_SECOND").await;
    for (marker, seen) in [
        ("ALPHA_MARKER", [true, false]),
        ("BETA_MARKER", [false, true]),
        ("NO_CLIENT_MARKER", [false, false]),
        ("ALPHA_SECOND", [true, false]),
    ] {
        assert_eq!([saw(alpha, marker), saw(beta, marker)], seen);
    }
}

fn says(integrity: &str, confidentiality: &str) -> Value {
    json!({"integrity": integrity, "confidentiality": confidentiality})
}

mod test_get_security_tools {
    use agent_framework_security::LabelTracker;

    #[test]
    fn test_get_security_tools_from_middleware() {
        let tools = LabelTracker::new().security_tools();
        let names: Vec<&str> = tools.iter().map(agent_framework_core::Tool::name).collect();
        assert_eq!(names, ["quarantined_llm", "inspect_variable"]);
    }
}

mod test_quarantined_llm_with_variable_ids {
    use agent_framework_security::{Integrity, Label};
    use serde_json::json;

    use super::super::{hides, result_label, store};
    use super::{ask, says};

    #[tokio::test]
    async fn test_quarantined_llm_with_single_variable_id() {
        let tracker = hides();
        let id = store(&tracker, "Test content for processing", &Label::untrusted());
        let arguments = json!({"prompt": "Process this content", "variable_ids": [id]});
        let (_, answer) = ask(&tracker, arguments).await;
        assert_eq!(answer["quarantined"], true);
        assert_eq!(answer["variables_processed"], json!([id]));
        assert_eq!(
            answer["content_summary"],
            json!([format!("{id}: 27 chars")])
        );
    }

    #[tokio::test]
    async fn test_quarantined_llm_with_multiple_variable_ids() {
        let tracker = hides();
        let one = store(&tracker, "First content", &Label::untrusted());
        let two = store(&tracker, "Second content", &Label::untrusted());
        let arguments = json!({"prompt": "Compare these", "variable_ids": [one, two]});
        let (_, answer) = ask(&tracker, arguments).await;
        assert_eq!(answer["quarantined"], true);
        assert_eq!(answer["variables_processed"], json!([one, two]));
        assert_eq!(answer["content_summary"].as_array().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn test_quarantined_llm_with_unknown_variable_id() {
        let arguments = json!({"prompt": "Process this", "variable_ids": ["var_nonexistent"]});
        let (_, answer) = ask(&hides(), arguments).await;
        assert_eq!(answer["quarantined"], true);
        assert_eq!(answer["security_label"]["integrity"], "untrusted");
        assert_eq!(answer["variables_processed"], json!(["var_nonexistent"]));
    }

    async fn check_data(key: &str) {
        let data = json!({"content": "Some external data", key: says("untrusted", "public")});
        let arguments = json!({"prompt": "Process this data", "labelled_data": {"data": data}});
        let (call, answer) = ask(&hides(), arguments).await;
        assert_eq!(answer["quarantined"], true);
        assert_eq!(answer["security_label"], says("untrusted", "public"));
        assert_eq!(result_label(&call).integrity, Integrity::Untrusted);
    }

    #[tokio::test]
    async fn test_quarantined_llm_without_variable_ids() {
        check_data("security_label").await;
    }

    #[tokio::test]
    async fn test_quarantined_llm_with_legacy_label_key() {
        check_data("label").await;
    }
}

mod test_middleware_set_current {
    use std::sync::{Arc, Mutex};

    use agent_framework_core::types::{Content, JsonMap};
    use agent_framework_core::{Tool, ToolContext};
    use agent_framework_security::{Scope, Security};
    use serde_json::json;

    use super::super::{hides, track};

    /// A tool that remembers the state that it finds.
    fn looks() -> (Tool, Arc<Mutex<Vec<Scope>>>) {
        let seen = Arc::<Mutex<Vec<Scope>>>::default();
        let found = Arc::clone(&seen);
        let schema = json!({"type": "object"});
        let tool = Tool::with_schema("look", "", schema, move |_: JsonMap, context| {
            let context: ToolContext = context;
            let scope = Security::of(&context).unwrap().scope.clone();
            found.lock().unwrap().push(scope);
            std::future::ready(Content::text("ok"))
        });
        (tool, seen)
    }

    #[tokio::test]
    async fn test_set_and_clear_current() {
        assert!(Security::of(&ToolContext::default()).is_none());
        let (tool, seen) = looks();
        let tracker = hides();
        let call = track(&tracker, &tool, json!({})).await;
        assert_eq!(seen.lock().unwrap()[0], tracker.scope(None));
        assert!(Security::of(&call.context).is_none());
    }

    #[tokio::test]
    async fn test_set_current_overwrites_previous() {
        let (tool, seen) = looks();
        let (one, two) = (hides(), hides());
        for tracker in [&one, &two] {
            let call = track(tracker, &tool, json!({})).await;
            assert!(Security::of(&call.context).is_none());
        }
        let expected = [one.scope(None), two.scope(None)];
        assert_eq!(*seen.lock().unwrap(), expected);
    }
}

mod test_quarantined_llm {
    use std::sync::Arc;

    use agent_framework_core::{ToolCall, from_fn};
    use agent_framework_security::{Confidentiality, Integrity, Label, PRINCIPALS};
    use agent_framework_testkit::{FakeClient, say};
    use serde_json::json;

    use super::super::{
        call, claims, context_label, hidden, hides, label_for, output, person, result_label, run,
        store, untrusted,
    };
    use super::{ask, says, with_client};

    #[tokio::test]
    async fn test_quarantined_llm_publishes_combined_confidentiality() {
        let tracker = hides();
        let id = store(&tracker, "identity secret", &label_for("user-a"));
        let arguments = json!({"prompt": "Summarize", "variable_ids": [id]});
        let (call, _) = ask(&tracker, arguments).await;
        let identity = Confidentiality::UserIdentity;
        let (_, hidden) = hidden(&tracker, &output(&call)[0]);
        for label in [result_label(&call), hidden] {
            assert_eq!(label.integrity, Integrity::Untrusted);
            assert_eq!(label.confidentiality, identity);
            assert_eq!(label.metadata[PRINCIPALS], person("user-a"));
        }
        let context = context_label(&tracker);
        assert_eq!(context.integrity, Integrity::Trusted);
        assert_eq!(context.confidentiality, identity);
    }

    #[tokio::test]
    async fn test_quarantined_llm_preserves_user_identity_when_principals_are_missing() {
        let tracker = hides();
        let label = untrusted(Confidentiality::UserIdentity);
        let id = store(&tracker, "identity secret", &label);
        let arguments = json!({"prompt": "Summarize", "variable_ids": [id]});
        let (call, _) = ask(&tracker, arguments).await;
        let label = result_label(&call);
        assert_eq!(label.integrity, Integrity::Untrusted);
        assert_eq!(label.confidentiality, Confidentiality::UserIdentity);
        assert!(!label.metadata.contains_key(PRINCIPALS));
    }

    #[tokio::test]
    async fn test_quarantined_llm_public_input_remains_public() {
        let tracker = hides();
        let mut claim = says("trusted", "public");
        claim["metadata"] = json!(["malformed"]);
        let data = json!({"content": "public information", "security_label": claim});
        let arguments = json!({"prompt": "Summarize", "labelled_data": {"data": data}});
        let (call, _) = ask(&tracker, arguments).await;
        let label = result_label(&call);
        assert_eq!(label.integrity, Integrity::Untrusted);
        assert_eq!(label.confidentiality, Confidentiality::Public);
        assert_eq!(context_label(&tracker), Label::default());
    }

    async fn check_private(arguments: serde_json::Value) {
        let tracker = hides();
        let (call, _) = ask(&tracker, arguments).await;
        let (_, hidden) = hidden(&tracker, &output(&call)[0]);
        for label in [result_label(&call), hidden] {
            assert_eq!(label.integrity, Integrity::Untrusted);
            assert_eq!(label.confidentiality, Confidentiality::Private);
        }
    }

    /// The label of the framework belongs to one content. When a middleware puts another one in its place, the policy of the tool
    /// counts, and the claim of the new content makes nothing looser.
    #[tokio::test]
    async fn test_quarantined_llm_invalid_label_falls_back_to_private() {
        let tracker = hides();
        let tools = tracker.security_tools();
        let mut call = call(&tools[0], json!({"prompt": "Summarize"}));
        let replaces = from_fn(|call: &mut ToolCall, next| {
            Box::pin(async move {
                next.run(call).await?;
                let partial = json!({"integrity": "untrusted"});
                call.output = Some(vec![claims("partial label", partial)]);
                Ok(())
            })
        });
        let chain = [Arc::clone(&tracker) as _, Arc::new(replaces) as _];
        run(&chain, &mut call).await.unwrap();
        let (_, hidden) = hidden(&tracker, &output(&call)[0]);
        for label in [result_label(&call), hidden] {
            assert_eq!(label.integrity, Integrity::Untrusted);
            assert_eq!(label.confidentiality, Confidentiality::Private);
        }
    }

    #[tokio::test]
    async fn test_quarantined_llm_partial_input_label_is_private() {
        let label = json!({"integrity": "trusted"});
        let data = json!({"content": "unknown information", "security_label": label});
        check_private(json!({"prompt": "Summarize", "labelled_data": {"data": data}})).await;
    }

    #[tokio::test]
    async fn test_quarantined_llm_malformed_input_is_private() {
        let label = says("trusted", "public");
        let data = json!({
            "public": {"content": "public information", "security_label": label},
            "malformed": "unlabeled information",
        });
        check_private(json!({"prompt": "Summarize", "labelled_data": data})).await;
    }

    #[tokio::test]
    async fn test_quarantined_llm_empty_input_placeholder_is_private() {
        let prompt = "Summarize sensitive instructions";
        let arguments = json!({"prompt": prompt, "variable_ids": [], "labelled_data": {}});
        check_private(arguments.clone()).await;
        let (_, answer) = ask(&hides(), arguments).await;
        let response = answer["response"].as_str().unwrap();
        assert!(response.contains("[Quarantined LLM Response]"));
    }

    #[tokio::test]
    async fn test_quarantined_llm_empty_input_client_response_is_private() {
        let client = FakeClient::default().with_final(say("client-produced sensitive response"));
        let tracker = with_client(&client);
        let prompt = "Summarize sensitive instructions";
        let arguments = json!({"prompt": prompt, "variable_ids": [], "labelled_data": {}});
        let (call, answer) = ask(&tracker, arguments).await;
        assert_eq!(answer["response"], "client-produced sensitive response");
        let label = result_label(&call);
        assert_eq!(label.integrity, Integrity::Untrusted);
        assert_eq!(label.confidentiality, Confidentiality::Private);
        assert_eq!(client.calls(), 1);
    }

    #[tokio::test]
    async fn test_quarantined_llm_returns_response() {
        let tracker = hides();
        let id = store(&tracker, "untrusted external data", &Label::untrusted());
        let arguments = json!({"prompt": "Summarize this data", "variable_ids": [id]});
        let (_, answer) = ask(&tracker, arguments).await;
        assert!(answer["response"].is_string());
        assert_eq!(answer["quarantined"], true);
        assert!(answer.get("auto_hidden").is_none());
    }

    #[tokio::test]
    async fn test_quarantined_llm_trusted_input() {
        let tracker = hides();
        let id = store(&tracker, "trusted system data", &Label::default());
        let arguments = json!({"prompt": "Process this", "variable_ids": [id]});
        let (call, answer) = ask(&tracker, arguments).await;
        assert!(answer["response"].is_string());
        assert_eq!(answer["quarantined"], true);
        // The answer of a model is untrusted, also when it read only trusted data.
        assert_eq!(result_label(&call).integrity, Integrity::Untrusted);
    }

    #[tokio::test]
    async fn test_quarantined_llm_multiple_variables() {
        let tracker = hides();
        let one = store(&tracker, "data1", &Label::untrusted());
        let two = store(&tracker, "data2", &Label::untrusted());
        let arguments = json!({"prompt": "Compare these", "variable_ids": [one, two]});
        let (_, answer) = ask(&tracker, arguments).await;
        assert_eq!(answer["quarantined"], true);
        assert_eq!(answer["variables_processed"], json!([one, two]));
    }

    #[test]
    fn test_quarantined_llm_declares_source_integrity() {
        let tool = hides().security_tools().remove(0);
        let policy = &tool.spec().additional_properties;
        assert_eq!(policy["source_integrity"], "untrusted");
        assert_eq!(policy["accepts_untrusted"], true);
    }
}

mod test_quarantine_client {
    use agent_framework_security::Label;
    use serde_json::json;

    use super::super::{hides, store};
    use super::*;

    #[tokio::test]
    async fn test_quarantined_llm_uses_real_client_when_set() {
        let summary = "This is a safe summary of the content.";
        let client = FakeClient::default().with_final(say(summary));
        let tracker = with_client(&client);
        let email = "Some email content with [INJECTION ATTEMPT]";
        let id = store(&tracker, email, &Label::untrusted());
        let arguments = json!({"prompt": "Summarize this email", "variable_ids": [id]});
        let (_, answer) = ask(&tracker, arguments).await;
        assert_eq!(answer["response"], summary);
        let request = client.requests().remove(0);
        let messages: Vec<_> = request.messages.visible().collect();
        let [system, user] = messages.as_slice() else {
            panic!("two messages");
        };
        assert_eq!(system.role.as_str(), "system");
        assert!(system.text().to_lowercase().contains("quarantined"));
        assert_eq!(user.role.as_str(), "user");
        assert!(user.text().contains("Summarize this email"));
        assert!(request.options.tools.is_empty());
        assert_eq!(request.options.tool_choice.unwrap().mode(), ToolMode::None);
        assert!(request.call.values.all_json().is_empty());
    }

    #[tokio::test]
    async fn test_quarantined_llm_fallback_without_client() {
        let tracker = hides();
        let id = store(&tracker, "Some content", &Label::default());
        let arguments = json!({"prompt": "Process this content", "variable_ids": [id]});
        let (_, answer) = ask(&tracker, arguments).await;
        let response = answer["response"].as_str().unwrap();
        assert!(response.contains("[Quarantined LLM Response] Processed:"));
    }

    #[tokio::test]
    async fn test_quarantined_llm_handles_client_error() {
        let error = Error::new(ErrorKind::ChatClient, "API Error");
        let client = FakeClient::default().with_final(error);
        let tracker = with_client(&client);
        let id = store(&tracker, "Some content", &Label::default());
        let arguments = json!({"prompt": "Process this", "variable_ids": [id]});
        let (_, answer) = ask(&tracker, arguments).await;
        let response = answer["response"].as_str().unwrap();
        assert!(response.contains("[Quarantined LLM Error]"));
        assert!(response.contains("API Error"));
    }

    #[tokio::test]
    async fn test_quarantined_llm_builds_correct_messages() {
        let client = FakeClient::default().with_final(say("Summary"));
        let tracker = with_client(&client);
        let one = store(&tracker, "Email 1: Hello world", &Label::untrusted());
        let two = json!({"subject": "Test", "body": "Content"});
        let two = store(&tracker, two, &Label::untrusted());
        let arguments = json!({"prompt": "Summarize both emails", "variable_ids": [one, two]});
        ask(&tracker, arguments).await;
        let request = client.requests().remove(0);
        let user = request.messages.visible().nth(1).unwrap().text();
        assert!(user.contains("Summarize both emails"));
        assert!(user.contains("Retrieved Content"));
        assert!(user.contains("Email 1: Hello world"));
        assert!(user.contains("\"subject\": \"Test\""));
    }
}
