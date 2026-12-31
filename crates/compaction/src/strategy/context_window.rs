//! Fits the list into the window of a model.

use std::sync::Arc;

use agent_framework_core::transcript::{CharacterEstimate, MessageList, Tokenizer};
use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, CompactionContext, CompactionStrategy};

use super::{ToolResultCompactionStrategy, TruncationStrategy, require};
use crate::groups::{GroupRef, Groups};
use crate::scope::Scope;

/// Makes the list smaller in two steps, by the size of the window of the model.
///
/// At half of the room for input, old tool calls become short texts. At 80 percent, the oldest groups go.
///
/// When the run knows the limit of the request or the tokens of its instructions and tools, the room is smaller.
#[derive(Clone)]
pub struct ContextWindowCompactionStrategy {
    window: u64,
    output: u64,
    tokenizer: Arc<dyn Tokenizer>,
    tool_part: f64,
    truncation_part: f64,
    limits: Limits,
    tools: ToolResultCompactionStrategy,
    truncation: TruncationStrategy,
}

#[derive(Clone, Copy)]
struct Limits {
    input: u64,
    tools: u64,
    truncation: u64,
}

impl ContextWindowCompactionStrategy {
    /// Sets the tokens of the window, and how many of them are for the answer.
    ///
    /// # Errors
    ///
    /// The window is 0, or it has no room for input.
    pub fn new(max_context_window_tokens: u64, max_output_tokens: u64) -> Result<Self> {
        require(
            max_context_window_tokens > 0,
            "max_context_window_tokens must be positive.",
        )?;
        require(
            max_output_tokens < max_context_window_tokens,
            "max_output_tokens must be >= 0 and < max_context_window_tokens.",
        )?;
        let tokenizer: Arc<dyn Tokenizer> = Arc::new(CharacterEstimate);
        let limits = Limits::new(max_context_window_tokens - max_output_tokens, 0.5, 0.8);
        Ok(Self {
            window: max_context_window_tokens,
            output: max_output_tokens,
            tool_part: 0.5,
            truncation_part: 0.8,
            limits,
            tools: ToolResultCompactionStrategy::new(4),
            truncation: limits.truncation(Arc::clone(&tokenizer))?,
            tokenizer,
        })
    }

    /// Sets at which part of the room for input each step starts, for example 0.5 and 0.8.
    ///
    /// # Errors
    ///
    /// A part is not above 0 and up to 1, or the second is smaller than the first.
    pub fn with_thresholds(mut self, tool_eviction: f64, truncation: f64) -> Result<Self> {
        let is_part = |part: f64| part > 0.0 && part <= 1.0;
        require(
            is_part(tool_eviction),
            "tool_eviction_threshold must be in (0.0, 1.0].",
        )?;
        require(
            is_part(truncation),
            "truncation_threshold must be in (0.0, 1.0].",
        )?;
        require(
            truncation >= tool_eviction,
            "truncation_threshold must be >= tool_eviction_threshold.",
        )?;
        self.tool_part = tool_eviction;
        self.truncation_part = truncation;
        self.limits = Limits::new(self.limits.input, tool_eviction, truncation);
        self.truncation
            .set_limits(self.limits.truncation, self.limits.tools)?;
        Ok(self)
    }

    /// Sets the counter. The default is an estimate.
    #[must_use]
    pub fn with_tokenizer(mut self, tokenizer: Arc<dyn Tokenizer>) -> Self {
        self.truncation = self.truncation.with_tokenizer(Arc::clone(&tokenizer));
        self.tokenizer = tokenizer;
        self
    }

    /// Sets how many of the newest groups of tool calls stay as they are. The default is 4.
    #[must_use]
    pub fn keep_last_tool_call_groups(mut self, groups: usize) -> Self {
        self.tools = self.tools.keeping(groups);
        self
    }

    /// Chooses whether the first message of a person always stays. The default is no.
    #[must_use]
    pub fn preserve_first_user_group(mut self, keeps: bool) -> Self {
        self.truncation = self.truncation.preserve_first_user_group(keeps);
        self
    }

    /// Keeps each group for which the rule is true.
    #[must_use]
    pub fn pin(mut self, rule: impl Fn(&GroupRef<'_>) -> bool + Send + Sync + 'static) -> Self {
        let rule = Arc::new(rule);
        let same = Arc::clone(&rule);
        self.tools = self.tools.pin(move |group| same(group));
        self.truncation = self.truncation.pin(move |group| rule(group));
        self
    }

    /// The tokens of the window.
    #[must_use]
    pub fn max_context_window_tokens(&self) -> u64 {
        self.window
    }

    /// The tokens for the answer.
    #[must_use]
    pub fn max_output_tokens(&self) -> u64 {
        self.output
    }

    /// The tokens for input.
    #[must_use]
    pub fn input_budget_tokens(&self) -> u64 {
        self.limits.input
    }

    /// The parts of the room for input at which each step starts.
    #[must_use]
    pub fn thresholds(&self) -> (f64, f64) {
        (self.tool_part, self.truncation_part)
    }

    fn groups<'a>(&'a self, list: &'a mut MessageList) -> Groups<'a> {
        Groups::of(list, Some(self.tokenizer.as_ref()))
    }

    /// The same strategy with the room that this request has for messages.
    fn within(&self, context: &CompactionContext) -> Result<Self> {
        let input = self.limits.input;
        let input = input.min(context.token_limit.unwrap_or(input));
        // Without any room, each group that can go must go.
        let input = input.saturating_sub(context.fixed_tokens).max(1);
        let mut strategy = self.clone();
        if let Some(tokenizer) = &context.tokenizer {
            strategy = strategy.with_tokenizer(Arc::clone(tokenizer));
        }
        strategy.limits = Limits::new(input, self.tool_part, self.truncation_part);
        let limit = strategy.limits.truncation.max(1);
        let target = strategy.limits.tools.max(1);
        strategy.truncation.set_limits(limit, target)?;
        Ok(strategy)
    }

    /// Runs the strategy at once. It only computes, so a program without async code can use it.
    pub fn compact_now(&self, messages: &mut MessageList) -> bool {
        let mut scope = Scope::open(messages);
        let mut changed = false;
        let mut view = self.groups(scope.list());
        if view.visible_tokens() > self.limits.tools {
            self.tools.decide(&mut view);
            changed = view.finish();
            view = self.groups(scope.list());
        }
        if view.visible_tokens() > self.limits.truncation {
            self.truncation.decide(&mut view);
        }
        let left = view.visible_tokens();
        changed |= view.finish();
        scope.close();
        if left > self.limits.input {
            // Safe in a log: `left` and `input` are numbers of tokens.
            tracing::warn!(
                compaction_strategy = self.name(),
                compaction_included_tokens_after = left,
                compaction_input_budget_tokens = self.limits.input,
                "Compaction could not fit protected messages within the input budget"
            );
        }
        changed
    }
}

impl Limits {
    fn new(input: u64, tools: f64, truncation: f64) -> Self {
        Self {
            input,
            tools: part_of(input, tools),
            truncation: part_of(input, truncation),
        }
    }

    fn truncation(self, tokenizer: Arc<dyn Tokenizer>) -> Result<TruncationStrategy> {
        Ok(TruncationStrategy::new(self.truncation, self.tools)?.with_tokenizer(tokenizer))
    }
}

#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a window has far less than 2^52 tokens, a part is between 0 and 1, and Python rounds down too"
)]
fn part_of(tokens: u64, part: f64) -> u64 {
    (tokens as f64 * part) as u64
}

impl CompactionStrategy for ContextWindowCompactionStrategy {
    fn name(&self) -> &'static str {
        "ContextWindowCompactionStrategy"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move { Ok(self.compact_now(messages)) })
    }

    fn compact_with<'a>(
        &'a self,
        messages: &'a mut MessageList,
        context: &'a CompactionContext,
    ) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            if context.token_limit.is_none()
                && context.fixed_tokens == 0
                && context.tokenizer.is_none()
            {
                return Ok(self.compact_now(messages));
            }
            Ok(self.within(context)?.compact_now(messages))
        })
    }

    fn tokenizer(&self) -> Option<Arc<dyn Tokenizer>> {
        Some(Arc::clone(&self.tokenizer))
    }
}
