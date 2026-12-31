//! A toolbox with a tool that needs a consent, and a host for an agent with it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_foundry_hosting_responses::{HistorySource, ResponsesHost};
use serde_json::{Value, json};

use super::model::Model;
use crate::support::models::kept;
use crate::support::sessions::Sessions;
use crate::support::{Caller, Reply, of_type};
use crate::toolboxes::{NEEDS_CONSENT, Remote, failure, ruled};

pub(super) const COMPLETED: &str = "learn___completed";
/// The tool that needs a consent.
pub(super) const PROTECTED: &str = "learn___protected";
pub(super) const LATER: &str = "learn___later";
pub(super) const TOOLS: [&str; 3] = [COMPLETED, PROTECTED, LATER];
pub(super) const LINK: &str = "https://test.consent.azure-apihub.net/authorize";

/// The failure of a call that needs one consent.
fn needs_consent() -> String {
    failure(&[("learn", "CONSENT_REQUIRED", LINK)])
}

/// A toolbox whose tool [`PROTECTED`] needs a consent.
pub(super) struct Guarded {
    pub(super) remote: Remote,
    is_authorized: Arc<AtomicBool>,
}

impl Guarded {
    pub(super) async fn start() -> Self {
        Self::failing(NEEDS_CONSENT, needs_consent()).await
    }

    /// The tool fails with this error.
    pub(super) async fn failing(code: i64, message: String) -> Self {
        let remote = Remote::start().await;
        let is_authorized = Arc::new(AtomicBool::new(false));
        let is_open = Arc::clone(&is_authorized);
        remote.answer("tools/call", move |request| {
            let is_protected = request.body["params"]["name"] == PROTECTED;
            if is_protected && !is_open.load(Ordering::SeqCst) {
                return request.error(code, &message);
            }
            request.result(json!({"content": [{"type": "text", "text": "search-result"}]}))
        });
        let toolbox = Self {
            remote,
            is_authorized,
        };
        toolbox.rule(&TOOLS, "never");
        toolbox
    }

    /// It has these tools with this rule for approvals.
    pub(super) fn rule(&self, names: &[&str], rule: &str) {
        let tools = names.iter().map(|name| ruled(name, rule.into()));
        self.remote.set_tools(tools);
    }

    /// The person gives the consent.
    pub(super) fn authorize(&self) {
        self.is_authorized.store(true, Ordering::SeqCst);
    }

    /// The names of all calls in their order.
    pub(super) fn calls(&self) -> Vec<String> {
        called(&self.remote)
    }

    /// An agent whose tools run one after the other.
    pub(super) fn agent(&self, model: &Model) -> ChatAgentBuilder {
        ChatAgent::builder(model.client())
            .tool_source(self.remote.toolbox())
            .tool_loop(|config| config.is_parallel = false)
    }

    pub(super) fn host(&self, model: &Model, history: HistorySource) -> (ResponsesHost, Sessions) {
        kept(self.agent(model).build().unwrap(), history)
    }

    pub(super) fn caller(&self, model: &Model, history: HistorySource) -> (Caller, Sessions) {
        let (host, sessions) = self.host(model, history);
        (Caller::local(host), sessions)
    }
}

/// The names of all calls of a server in their order.
pub(super) fn called(remote: &Remote) -> Vec<String> {
    let calls = remote.http.calls("tools/call").into_iter();
    calls
        .map(|call| call.body["params"]["name"].as_str().unwrap().to_owned())
        .collect()
}

/// The items of this type, in an answer that can also be incomplete or failed.
pub(super) fn items(reply: &Reply, kind: &str) -> Vec<Value> {
    of_type(reply.answer()["output"].as_array().unwrap(), kind)
}

/// The links of all consents in an answer. In a stream each of them has one last event.
pub(super) fn links(reply: &Reply) -> Vec<String> {
    let link = |item: &Value| item["consent_link"].as_str().unwrap().to_owned();
    let items = items(reply, "oauth_consent_request");
    let links: Vec<String> = items.iter().map(link).collect();
    if reply.is_stream() {
        let events = reply.events_of("response.output_item.done").into_iter();
        let done: Vec<Value> = events.map(|event| event["item"].clone()).collect();
        let done = of_type(&done, "oauth_consent_request");
        assert_eq!(done.iter().map(link).collect::<Vec<_>>(), links);
    }
    links
}

/// The texts of the results of all tools.
pub(super) fn results(reply: &Reply) -> Vec<String> {
    let items = items(reply, "function_call_output").into_iter();
    items
        .map(|item| item["output"].as_str().unwrap().to_owned())
        .collect()
}

/// The ids of the calls of these items.
pub(super) fn call_ids(items: &[Value]) -> Vec<&str> {
    let items = items.iter();
    items
        .map(|item| item["call_id"].as_str().unwrap())
        .collect()
}

/// The results of the usual three tools: the one in the middle waits for a consent.
pub(super) fn assert_waits(results: &[String]) {
    assert_eq!(results.len(), 3, "{results:?}");
    assert_eq!(results[0], "search-result");
    assert!(
        results[1].contains("OAuth consent is required"),
        "{results:?}"
    );
    assert_eq!(results[2], "search-result");
}

pub(super) fn assert_status(reply: &Reply, status: &str) {
    let answer = reply.answer();
    assert_eq!(answer["status"], status, "{answer}");
}
