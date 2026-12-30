//! Middleware for all three places.

use std::sync::Arc;

use super::{AgentContext, ChatContext, Middleware, ToolCall};

/// Middleware for all three places. The first one of a list is the outermost one.
#[derive(Clone, Default)]
pub struct MiddlewareSet {
    /// Around a run.
    pub agent: Vec<Arc<dyn Middleware<AgentContext>>>,
    /// Around each model call.
    pub chat: Vec<Arc<dyn Middleware<ChatContext>>>,
    /// Around each tool call.
    pub tool: Vec<Arc<dyn Middleware<ToolCall>>>,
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

    /// Adds others inside of these ones.
    pub fn extend(&mut self, inner: Self) {
        self.agent.extend(inner.agent);
        self.chat.extend(inner.chat);
        self.tool.extend(inner.tool);
    }

    /// True without any middleware.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.agent.is_empty() && self.chat.is_empty() && self.tool.is_empty()
    }
}
