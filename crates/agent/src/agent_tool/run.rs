//! One call: the inner agent works, and its answer becomes the result.

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, Content, ContentKind, JsonMap, Result};
use agent_framework_core::{
    Agent, AgentInfo, BoxFuture, RunRequest, Session, ToolBody, ToolContext, ToolError, Values,
};
use futures_util::StreamExt as _;
use serde_json::Value;

use super::OnUpdate;
use super::state::SharedState;
use crate::{CurrentSession, OwnKeys, RunEnd};

/// The code of the tool.
pub(super) struct Delegate {
    pub(super) agent: Arc<dyn Agent>,
    /// For the texts of errors.
    pub(super) name: String,
    pub(super) argument: String,
    pub(super) shares_session: bool,
    pub(super) on_update: Option<OnUpdate>,
}

impl ToolBody for Delegate {
    fn call(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        Box::pin(async move {
            let shared = match &context.session {
                Some(outer) if self.shares_session => Some(self.share(outer, &context)?),
                _ => None,
            };
            let session = shared.as_ref().map(|shared| shared.session().clone());
            let answer = self.run(&arguments, session.unwrap_or_default(), context);
            let answer = answer.await;
            // The changes go back also after an error. When somebody drops the call, `SharedState` does it itself.
            let returned = shared.map_or(Ok(()), SharedState::give_back);
            let answer = answer?;
            returned?;
            self.result_of(&answer)
        })
    }

    fn agent(&self) -> Option<&Arc<dyn Agent>> {
        Some(&self.agent)
    }
}

impl Delegate {
    /// Makes the session of the inner agent from the one of the outer agent.
    fn share(&self, outer: &Session, context: &ToolContext) -> Result<SharedState, ToolError> {
        let name = &self.name;
        let outer_keys = match context.values.get::<OwnKeys>() {
            Some(keys) => keys.clone(),
            None if outer.state()?.is_empty() => OwnKeys::default(),
            None => {
                return Err(ToolError::message(format!(
                    "Agent tool '{name}' cannot safely propagate a non-empty parent session because the invocation path did not provide parent provider-owned session state keys. Use the automatic function-calling loop, give the tool a value of the type `OwnKeys`, or do not share the session."
                )));
            }
        };
        let approvals: BTreeSet<String> = self.agent.approval_keys().into_iter().collect();
        let both: Vec<_> = approvals.intersection(&outer_keys.approvals).collect();
        if !both.is_empty() {
            return Err(ToolError::message(format!(
                "Agent tool '{name}' cannot share its parent session because parent and child approval middleware use the same key: {both:?}. Configure different keys or do not share the session."
            )));
        }
        let mut private = approvals;
        private.extend(self.agent.session_keys());
        private.extend(outer_keys.session);
        private.extend(outer_keys.approvals);
        private.extend(outer_keys.histories);
        Ok(SharedState::new(outer, private)?)
    }

    /// Runs the inner agent. It is always a stream, so that its reader sees each update at once.
    async fn run(
        &self,
        arguments: &JsonMap,
        session: Session,
        context: ToolContext,
    ) -> Result<AgentResponse> {
        let task = arguments.get(&self.argument).and_then(Value::as_str);
        let mut request = RunRequest::new(task.unwrap_or_default());
        request.session = Some(session);
        request.stop = context.stop.clone();
        request.values = child_values(&context.values);
        let mut stream = self.agent.respond(request);
        if let Some(show) = &self.on_update {
            let context = Arc::new(context);
            while let Some(update) = stream.next().await {
                show(update?, Arc::clone(&context)).await;
            }
        }
        stream.finish().await
    }

    /// The text of the answer, or what the inner agent still needs from a person.
    fn result_of(&self, answer: &AgentResponse) -> Result<Vec<Content>, ToolError> {
        let mut others = Vec::new();
        let mut asked = BTreeSet::new();
        for request in answer.user_input_requests() {
            match request.as_approval_request() {
                Some(approval) => {
                    asked.insert(name_of(&approval.function_call));
                }
                None => others.push(request.clone()),
            }
        }
        if asked.is_empty() && others.is_empty() {
            return Ok(vec![Content::text(answer.text())]);
        }
        if !asked.is_empty() {
            let asked = Vec::from_iter(asked).join(", ");
            let text = format!(
                "Agent tool '{}' cannot continue because its sub-agent requested approval for {asked}. Configure approval middleware with rules on the sub-agent for immediate policy decisions. Use a workflow for interactive, delayed, or durable approval.",
                self.name
            );
            if others.is_empty() {
                return Err(ToolError::message(text));
            }
            // Safe in a log: `text` has only the names of tools.
            tracing::warn!("{text}");
        }
        Err(ToolError::NeedsInput(others))
    }
}

/// The values of the program for an agent that a tool starts. Facts about the outer run stay out.
#[must_use]
pub fn child_values(outer: &Values) -> Values {
    let mut values = outer.clone();
    let typed = values.typed_mut();
    typed.remove::<OwnKeys>();
    typed.remove::<AgentInfo>();
    typed.remove::<RunEnd>();
    typed.remove::<CurrentSession>();
    values
}

/// The name of the tool that waits for an approval.
fn name_of(call: &Content) -> &str {
    let name = match &call.kind {
        ContentKind::FunctionCall(call) => &call.name,
        ContentKind::McpCall(call) => &call.tool_name,
        _ => "",
    };
    if name.is_empty() { "<unknown>" } else { name }
}
