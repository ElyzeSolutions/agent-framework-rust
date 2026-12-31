//! Keeps what was looked at before a call, and gives the real arguments to the tool alone.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::types::JsonMap;
use agent_framework_core::{
    ArgumentError, HiddenArguments, Session, Tool, ToolCall, ToolContext, ToolError, same_arguments,
};

use crate::facts::unsafe_run;
use crate::policy::ToolPolicy;
use crate::references::Resolved;
use crate::{CallLabels, Security};

const CHANGED: &str = "Function arguments changed after security middleware processed them. Install argument-repair middleware before security middleware.";
const CHANGED_BY_CHECK: &str =
    "Function arguments changed during validation after FIDES policy approval.";

/// One call as the tracker saw it. The policy decides about exactly this, so the tool gets exactly this.
pub(crate) struct Preflight {
    pub(crate) security: Security,
    pub(crate) policy: ToolPolicy,
    pub(crate) resolved: Resolved,
    pub(crate) labels: CallLabels,
    /// One of the two tools of this crate, and not a tool with the same name.
    pub(crate) is_security_tool: bool,
    arguments: JsonMap,
    values: JsonMap,
    session: Option<Session>,
    id: String,
    call_id: String,
    is_approved: AtomicBool,
    is_open: AtomicBool,
}

impl Preflight {
    pub(crate) fn new(
        call: &ToolCall,
        security: Security,
        policy: ToolPolicy,
        resolved: Resolved,
        labels: CallLabels,
        is_security_tool: bool,
    ) -> Arc<Self> {
        let context = &call.context;
        Arc::new(Self {
            security,
            policy,
            resolved,
            labels,
            is_security_tool,
            arguments: call.arguments.clone(),
            values: context.values.all_json().clone(),
            session: context.session.clone(),
            id: context.id.clone(),
            call_id: context.call_id.clone(),
            is_approved: AtomicBool::new(false),
            is_open: AtomicBool::new(false),
        })
    }

    /// A person approved these resolved arguments against the policy.
    pub(crate) fn approve(&self) {
        self.is_approved.store(true, Ordering::Release);
    }

    /// True when the tool got the arguments.
    pub(crate) fn is_open(&self) -> bool {
        self.is_open.load(Ordering::Acquire)
    }

    /// An error about wrong arguments can show a part of a hidden content, and the model reads the error.
    pub(crate) fn without_values(&self, error: ToolError, tool: &Tool) -> ToolError {
        match error {
            ToolError::InvalidArguments(_) if !self.resolved.labels.is_empty() => {
                let detail = format!("Invalid arguments for '{}'.", tool.name());
                ArgumentError::new("*", "does not fit", detail).into()
            }
            other => other,
        }
    }

    /// # Errors
    ///
    /// Somebody changed the call after the security middleware looked at it.
    pub(crate) fn check(&self, call: &ToolCall) -> Result<(), ToolError> {
        let context = &call.context;
        let is_same = same_arguments(&self.arguments, &call.arguments)
            && same_arguments(&self.values, context.values.all_json())
            && self.session == context.session
            && self.id == context.id
            && self.call_id == context.call_id;
        if is_same {
            Ok(())
        } else {
            Err(unsafe_run(CHANGED))
        }
    }
}

impl HiddenArguments for Preflight {
    fn open(&self, call: &ToolCall, context: &mut ToolContext) -> Result<JsonMap, ToolError> {
        self.check(call)?;
        if let [first, ..] = self.policy.errors.as_slice() {
            return Err(unsafe_run(format!("Invalid FIDES policy: {first}")));
        }
        let resolved = &self.resolved;
        let arguments = call.tool().check_arguments(resolved.arguments.clone());
        let arguments = arguments.map_err(|error| self.without_values(error, call.tool()))?;
        let mut rewritten = resolved.rewritten.clone();
        if !same_arguments(&arguments, &resolved.arguments) {
            if self.is_approved.load(Ordering::Acquire) {
                return Err(unsafe_run(CHANGED_BY_CHECK));
            }
            rewritten.widen(&arguments, &resolved.values);
        }
        context.values.all_json_mut().clone_from(&resolved.values);
        let values = context.values.typed_mut();
        values.insert(rewritten);
        values.insert(self.security.clone());
        self.is_open.store(true, Ordering::Release);
        Ok(arguments)
    }
}

/// The preflight of a call. `None`: no tracker is around this call.
pub(crate) fn preflight_of(call: &ToolCall) -> Option<Arc<Preflight>> {
    call.metadata.get::<Arc<Preflight>>().cloned()
}

/// Takes everything away that the tracker gave the call.
pub(crate) fn clear(call: &mut ToolCall) {
    call.hidden = None;
    call.metadata.typed_mut().remove::<Arc<Preflight>>();
}
