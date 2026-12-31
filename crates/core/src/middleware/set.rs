//! Middleware for all three places.

use std::sync::Arc;

use super::{AgentContext, ChatContext, Middleware, ToolCall, ToolGate};

/// Middleware for all three places, and the gates of tools. The first middleware of a list is the outermost one.
#[derive(Clone, Default)]
pub struct MiddlewareSet {
    /// Around a run.
    pub agent: Vec<Arc<dyn Middleware<AgentContext>>>,
    /// Around each model call.
    pub chat: Vec<Arc<dyn Middleware<ChatContext>>>,
    /// Around each tool call.
    pub tool: Vec<Arc<dyn Middleware<ToolCall>>>,
    /// Before each new tool call. The first one that does not let a call pass decides.
    pub gates: Vec<Arc<dyn ToolGate>>,
}

impl MiddlewareSet {
    /// No middleware.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds one around a run.
    #[must_use]
    pub fn with_agent(mut self, middleware: impl Middleware<AgentContext> + 'static) -> Self {
        self.agent.push(Arc::new(middleware));
        self
    }

    /// Adds one around each model call.
    #[must_use]
    pub fn with_chat(mut self, middleware: impl Middleware<ChatContext> + 'static) -> Self {
        self.chat.push(Arc::new(middleware));
        self
    }

    /// Adds one around each tool call.
    #[must_use]
    pub fn with_tool(mut self, middleware: impl Middleware<ToolCall> + 'static) -> Self {
        self.tool.push(Arc::new(middleware));
        self
    }

    /// Adds a gate for new tool calls.
    #[must_use]
    pub fn with_gate(mut self, gate: impl ToolGate + 'static) -> Self {
        self.gates.push(Arc::new(gate));
        self
    }

    /// Adds others inside of these ones.
    pub fn extend(&mut self, inner: Self) {
        self.agent.extend(inner.agent);
        self.chat.extend(inner.chat);
        self.tool.extend(inner.tool);
        self.gates.extend(inner.gates);
    }

    /// True without any middleware.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.agent.is_empty()
            && self.chat.is_empty()
            && self.tool.is_empty()
            && self.gates.is_empty()
    }
}
