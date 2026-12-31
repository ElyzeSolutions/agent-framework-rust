//! The question before each tool.

use std::sync::Arc;

use agent_framework_core::types::FunctionCall;
use async_trait::async_trait;
use copilot_sdk::hooks::{
    HookActor, HookContext, HookEvent, HookOutput, PreToolUseInput, PreToolUseOutput, SessionHooks,
};
use tracing::Instrument;

use crate::callbacks::PreToolUseCallback;
use crate::desk::Desk;

/// The functions of the caller, and the question about the tools that need an approval.
pub(crate) struct Hooks {
    /// The functions that the caller gave to the SDK.
    pub(crate) handlers: Option<Arc<dyn SessionHooks>>,
    pub(crate) pre_tool_use: Option<PreToolUseCallback>,
    /// The names of the tools that ask. It is empty when the caller decides.
    pub(crate) guarded: Vec<String>,
    pub(crate) desk: Arc<Desk>,
}

#[async_trait]
impl SessionHooks for Hooks {
    async fn on_hook_with_actor(&self, event: HookEvent, actor: HookActor) -> HookOutput {
        match (event, &self.handlers) {
            (HookEvent::PreToolUse { input, ctx }, _) => {
                let look = self.before_tool(input, ctx, actor);
                let output = look.instrument(self.desk.span()).await;
                output.map_or(HookOutput::None, HookOutput::PreToolUse)
            }
            (event, Some(handlers)) => handlers.on_hook_with_actor(event, actor).await,
            _ => HookOutput::None,
        }
    }
}

impl Hooks {
    async fn before_tool(
        &self,
        input: PreToolUseInput,
        ctx: HookContext,
        actor: HookActor,
    ) -> Option<PreToolUseOutput> {
        let is_guarded = self.guarded.contains(&input.tool_name);
        let mut output = None;
        if let Some(handlers) = &self.handlers {
            // These functions know more about the SDK, so they go first.
            let event = HookEvent::PreToolUse {
                input: input.clone(),
                ctx: ctx.clone(),
            };
            if let HookOutput::PreToolUse(own) = handlers.on_hook_with_actor(event, actor).await {
                output = Some(own);
            }
        }
        if output.is_none()
            && let Some(look) = &self.pre_tool_use
        {
            output = look(input.clone(), ctx).await;
        }
        if !is_guarded {
            return output;
        }
        let output = output.get_or_insert_default();
        match output.permission_decision.as_deref() {
            Some("allow") => {
                let arguments = output.modified_args.as_ref().unwrap_or(&input.tool_args);
                let arguments = arguments.as_object().cloned().unwrap_or_default();
                // The hook does not know the id of the call.
                let mut call = FunctionCall::new("", &input.tool_name, arguments);
                call.id = Some(String::new());
                self.desk.allow(call);
            }
            Some(_) => {}
            None => {
                output.permission_decision = Some("ask".to_owned());
                output.permission_decision_reason = Some(format!(
                    "Tool '{}' is marked as requiring approval (approval_mode='always_require').",
                    input.tool_name
                ));
            }
        }
        Some(output.clone())
    }
}
