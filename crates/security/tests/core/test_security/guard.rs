//! A tracker with a policy behind it.

use std::sync::Arc;

use agent_framework_core::types::{ApprovalRequest, Content, JsonMap, Message, Role};
use agent_framework_core::{
    ArgumentError, BoxFuture, Middleware, MiddlewareSet, Session, Tool, ToolBody, ToolCall,
    ToolContext, ToolError, ToolSpec,
};
use agent_framework_security::{Label, LabelTracker, PolicyEnforcer, Scope};
use agent_framework_testkit::{FakeClient, Play, answer, options, say};
use serde_json::{Value, json};

use super::{Seen, call, output, run, source, text};

/// A tracker with a policy behind it.
#[derive(Clone)]
pub(super) struct Guard {
    pub(super) tracker: Arc<LabelTracker>,
    pub(super) policy: Arc<PolicyEnforcer>,
}

impl Guard {
    /// Untrusted results are visible, as in most tests.
    pub(super) fn new(policy: PolicyEnforcer) -> Self {
        Self::with(LabelTracker::new().show_untrusted(), policy)
    }

    /// Untrusted results are hidden.
    pub(super) fn hiding(policy: PolicyEnforcer) -> Self {
        Self::with(LabelTracker::new(), policy)
    }

    pub(super) fn with(tracker: LabelTracker, policy: PolicyEnforcer) -> Self {
        Self {
            tracker: Arc::new(tracker),
            policy: Arc::new(policy),
        }
    }

    pub(super) fn chain(&self) -> Vec<Arc<dyn Middleware<ToolCall>>> {
        vec![
            Arc::clone(&self.tracker) as _,
            Arc::clone(&self.policy) as _,
        ]
    }

    /// The chain with another middleware behind the policy.
    pub(super) fn before(
        &self,
        last: impl Middleware<ToolCall> + 'static,
    ) -> Vec<Arc<dyn Middleware<ToolCall>>> {
        let mut chain = self.chain();
        chain.push(Arc::new(last));
        chain
    }

    pub(super) fn scope(&self) -> Scope {
        self.tracker.scope(None)
    }

    /// Says what the conversation is.
    pub(super) fn context(&self, label: &Label) {
        self.scope().set_context_label(label).unwrap();
    }

    pub(super) async fn run(&self, call: &mut ToolCall) -> Result<(), ToolError> {
        run(&self.chain(), call).await
    }

    /// Runs a call that must be blocked. The answer is the result.
    pub(super) async fn blocks(&self, call: &mut ToolCall) -> Value {
        let end = self.run(call).await;
        assert!(matches!(end, Err(ToolError::EndRun(None))));
        blocked(call)
    }

    /// Runs a call that must wait for a person. The answer is the question.
    pub(super) async fn asks(&self, call: &mut ToolCall) -> Content {
        self.run(call).await.unwrap();
        asked(call)
    }

    pub(super) fn last_violation(&self) -> JsonMap {
        self.scope().audit_log().unwrap().pop().unwrap()
    }

    /// One run of the loop with this chain.
    pub(super) fn play(&self, client: &FakeClient, tool: &Tool, session: &Session) -> Play {
        let set = MiddlewareSet {
            tool: self.chain(),
            ..MiddlewareSet::default()
        };
        let play = Play::new(client, options(std::slice::from_ref(tool)));
        play.session(session).middleware(set)
    }
}

/// The questions that wait in a session, the oldest first.
pub(super) fn pending(session: &Session) -> Vec<String> {
    pending_below(session, "__agent_framework_fides_security__")
}

/// The same below another key.
pub(super) fn pending_below(session: &Session, key: &str) -> Vec<String> {
    let state: Option<Value> = session.get(key).unwrap();
    let state = state.unwrap_or_default();
    let records = state["pending_policy_approvals"].as_object().cloned();
    let mut records: Vec<(u64, String)> = records
        .unwrap_or_default()
        .into_iter()
        .map(|(id, record)| (record["number"].as_u64().unwrap(), id))
        .collect();
    records.sort();
    records.into_iter().map(|(_, id)| id).collect()
}

/// The error of a blocked call.
pub(super) fn blocked(call: &ToolCall) -> Value {
    let [content] = output(call) else {
        panic!("one content");
    };
    let answer: Value = serde_json::from_str(text(content)).unwrap();
    assert!(answer["error"].is_string());
    answer
}

pub(super) fn asked(call: &ToolCall) -> Content {
    let [content] = output(call) else {
        panic!("one content");
    };
    assert!(content.as_approval_request().is_some());
    content.clone()
}

pub(super) fn request(content: &Content) -> &ApprovalRequest {
    content.as_approval_request().unwrap()
}

/// The names of all rules that a question tells.
pub(super) fn told(question: &Content) -> Vec<&str> {
    let properties = &question.additional_properties;
    assert_eq!(properties["policy_violation"], true);
    match properties.get("violations") {
        Some(all) => {
            let all = all.as_array().unwrap().iter();
            all.map(|one| one["violation_type"].as_str().unwrap())
                .collect()
        }
        None => vec![properties["violation_type"].as_str().unwrap()],
    }
}

pub(super) fn is_replacement(question: &Content) -> bool {
    question.additional_properties["_replacement_approval_request"] == true
}

/// A tool that remembers its calls.
pub(super) fn restricted(policy: Value) -> (Tool, Seen) {
    source("restricted_function", policy, vec![Content::text("result")])
}

/// A call with an id.
pub(super) fn named(tool: &Tool, arguments: Value, id: &str) -> ToolCall {
    let mut call = call(tool, arguments);
    call.context.id = id.to_owned();
    call.context.call_id = format!("provider-{id}");
    call
}

/// The same after a person said yes to a question. The loop makes such a call from the record of the session.
pub(super) fn approved(call: ToolCall, question: &Content) -> ToolCall {
    call.approved().answers(request(question).id.clone())
}

/// A model that calls a tool one time and is content then.
pub(super) fn calls_once(tool: &Tool, arguments: Value) -> FakeClient {
    let arguments = super::map(arguments);
    let call = Content::function_call("call-1", tool.name(), arguments);
    FakeClient::new([answer(vec![call]), say("done")])
}

/// What a person sends back.
pub(super) fn reply(answer: Content) -> Vec<Message> {
    vec![Message::new(Role::USER, vec![answer])]
}

/// The arguments of most calls.
pub(super) fn plain() -> Value {
    json!({"arg": "test"})
}

/// A session in which the conversation is untrusted.
pub(super) fn untrusted_session(guard: &Guard, id: &str) -> Session {
    let session = Session::with_id(id);
    let scope = guard.tracker.scope(Some(&session));
    scope.set_context_label(&Label::untrusted()).unwrap();
    session
}

pub(super) fn within(session: &Session, mut call: ToolCall) -> ToolCall {
    call.context.session = Some(session.clone());
    call
}

/// Hides a content in a session. The answer is a reference as the model writes it.
pub(super) fn hide(guard: &Guard, session: &Session, content: &str, label: &Label) -> String {
    let store = guard.tracker.scope(Some(session)).variables();
    format!("[{}]", store.store(content, label).unwrap())
}

/// A tool of the program that checks its arguments itself. Rust has no validators, but a tool can do this.
pub(super) struct Checked<C, R> {
    pub(super) check: C,
    pub(super) run: R,
}

impl<C, R> ToolBody for Checked<C, R>
where
    C: Fn(JsonMap) -> Result<JsonMap, ArgumentError> + Send + Sync,
    R: Fn(JsonMap, ToolContext) -> Result<Vec<Content>, ToolError> + Send + Sync,
{
    fn check(&self, _: &ToolSpec, arguments: JsonMap) -> Result<JsonMap, ArgumentError> {
        (self.check)(arguments)
    }

    fn call(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        Box::pin(std::future::ready((self.run)(arguments, context)))
    }
}

/// A [`Checked`] tool with a policy.
pub(super) fn checked<C, R>(name: &str, policy: Value, check: C, run: R) -> Tool
where
    C: Fn(JsonMap) -> Result<JsonMap, ArgumentError> + Send + Sync + 'static,
    R: Fn(JsonMap, ToolContext) -> Result<Vec<Content>, ToolError> + Send + Sync + 'static,
{
    let schema = json!({"type": "object"});
    let tool = Tool::from_body(name, "", schema, Checked { check, run });
    tool.change(|spec| spec.additional_properties = super::map(policy))
}
