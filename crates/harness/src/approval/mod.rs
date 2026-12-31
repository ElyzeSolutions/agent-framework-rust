//! Approvals that a person gives once for several calls, and approvals that the program gives itself.
//!
//! Without it, each batch of calls gives all its requests to the caller at the same time, and each one needs its own answer.
//! [`ToolApproval`] is middleware around the run that adds three things:
//!
//! - **One request at a time.** The caller sees the first request. The others wait in the session, and the model hears nothing before
//!   each one has an answer.
//! - **Standing approvals.** [`always_approve_tool`] and [`always_approve_tool_with_arguments`] make an answer that is also valid for
//!   later calls of this session. The rule comes from the call of the record, not from the answer.
//! - **Automatic approvals.** A rule of the program looks at the call and says yes.
//!
//! When all requests of an answer have a yes, the run goes on without the caller.

mod answer;
mod round;
mod rule;
mod state;
mod taken;

use std::sync::Arc;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, FunctionCall, Result};
use agent_framework_core::{
    AgentContext, BoxFuture, Middleware, MiddlewareFuture, Next, Session, keys,
};

pub use answer::{always_approve_tool, always_approve_tool_with_arguments};
pub use rule::{ApprovalScope, ToolApprovalRule};

use crate::rounds::Rounds;
use state::State;

type AutoRule = Arc<dyn Fn(&FunctionCall) -> BoxFuture<'static, bool> + Send + Sync>;

/// Agent middleware for approvals. Put it around all other middleware of the agent, and run the agent with a session.
///
/// A rule matches the **name** of a tool. So no two tools of an agent that come from different places, for example from an MCP server,
/// may have the same name: the second one would have the rights of the first one. The rules belong to the session. All callers that
/// share it share its approvals.
///
/// An argument that the program sets, for example with `force_values` of an MCP server, has in the call the value that the model wrote. The
/// tool does not take it, so no rule may trust it. Show a person the request with
/// [`Content::shown_call`](agent_framework_core::types::Content::shown_call): there the value is the text "set by the program".
///
/// ```
/// use agent_framework_core::MiddlewareSet;
/// use agent_framework_harness::approval::ToolApproval;
///
/// let approval = ToolApproval::new().approve_if(|call| call.name == "read_file");
/// let middleware = MiddlewareSet::new().with_agent(approval);
/// ```
#[derive(Clone)]
pub struct ToolApproval {
    key: String,
    auto_rules: Vec<AutoRule>,
}

impl Default for ToolApproval {
    fn default() -> Self {
        Self::new()
    }
}

impl ToolApproval {
    /// Approvals without a rule of the program. They are in the session under the key `tool_approval`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            key: keys::APPROVALS.to_owned(),
            auto_rules: Vec::new(),
        }
    }

    /// Keeps the state under another key. Two agents that share a session need two keys.
    #[must_use]
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = key.into();
        self
    }

    /// Adds a rule that approves a call without a person. The rules are asked in their order, and the first yes counts.
    ///
    /// A call can also be one that runs at the provider of the model, see [`FunctionCall::hosted`]. Test this field when the rule is
    /// only for tools of the program.
    #[must_use]
    pub fn approve_if(
        mut self,
        rule: impl Fn(&FunctionCall) -> bool + Send + Sync + 'static,
    ) -> Self {
        let rule = move |call: &FunctionCall| -> BoxFuture<'static, bool> {
            Box::pin(std::future::ready(rule(call)))
        };
        self.auto_rules.push(Arc::new(rule));
        self
    }

    /// The same for a rule that must wait, for example for another service. When its check fails, it must say no: then a person
    /// decides.
    #[must_use]
    pub fn approve_if_async<F, B>(mut self, rule: F) -> Self
    where
        F: Fn(FunctionCall) -> B + Send + Sync + 'static,
        B: Future<Output = bool> + Send + 'static,
    {
        let rule =
            move |call: &FunctionCall| -> BoxFuture<'static, bool> { Box::pin(rule(call.clone())) };
        self.auto_rules.push(Arc::new(rule));
        self
    }

    /// Approves each call without a person, whatever the tool and its arguments are.
    ///
    /// **Use it only where nobody else can write a part of the input**, for example in a closed test environment: a text from outside can
    /// make a model call any tool.
    #[must_use]
    pub fn approve_all(self) -> Self {
        self.approve_if(|_| true)
    }

    /// The standing approvals of a session, for example to show them to the person who gave them.
    ///
    /// # Errors
    ///
    /// The state of the session is damaged.
    pub fn rules(&self, session: &Session) -> Result<Vec<ToolApprovalRule>> {
        self.state(session).rules()
    }

    /// Adds a standing approval.
    ///
    /// # Errors
    ///
    /// The state of the session is damaged.
    pub fn add_rule(&self, session: &Session, rule: ToolApprovalRule) -> Result<()> {
        self.state(session).add_rule(rule)
    }

    /// Takes a standing approval back. The answer says whether it was there.
    ///
    /// # Errors
    ///
    /// The state of the session is damaged.
    pub fn remove_rule(&self, session: &Session, rule: &ToolApprovalRule) -> Result<bool> {
        self.state(session).remove_rule(rule)
    }

    fn state(&self, session: &Session) -> State {
        State {
            session: session.clone(),
            key: self.key.clone(),
        }
    }

    /// True when a standing approval or a rule of the program allows the call. A standing approval comes first.
    async fn allows(&self, rules: &[ToolApprovalRule], call: &FunctionCall) -> bool {
        if rules.iter().any(|rule| rule.matches(call)) {
            return true;
        }
        for rule in &self.auto_rules {
            if rule(call).await {
                return true;
            }
        }
        false
    }
}

impl Middleware<AgentContext> for ToolApproval {
    fn handle<'a>(
        &'a self,
        context: &'a mut AgentContext,
        next: Next<'a, AgentContext>,
    ) -> MiddlewareFuture<'a, AgentContext> {
        mark_feature_used(features::TOOL_APPROVAL);
        Box::pin(async move {
            let Some(session) = &context.request.session else {
                // The name is the one of the Python version.
                let text = "ToolApprovalMiddleware requires an AgentSession.";
                return Err(Error::new(ErrorKind::AgentInvalidRequest, text).into());
            };
            let state = self.state(session);
            let approval = self.clone();
            Rounds::start(context, &next, move |rounds| {
                round::run(approval, state, rounds)
            })
            .await
        })
    }

    fn session_keys(&self) -> Vec<String> {
        vec![self.key.clone()]
    }
}
