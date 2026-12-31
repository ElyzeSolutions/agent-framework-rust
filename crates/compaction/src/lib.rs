//! Makes long conversations smaller for Agent Framework for Rust.
//!
//! Compaction deletes nothing. It hides messages from the model and puts summaries in their place. A call, its reasoning and its
//! result are one group, and a group is never cut.
//!
//! - [`apply_compaction`]: runs a strategy before a model call. [`MessageList::take_changes`] then has the decisions for the run.
//! - [`apply_compaction_with`]: the same, with the limit and the other tokens of the request.
//! - The strategies: [`TruncationStrategy`], [`SlidingWindowStrategy`], [`ToolResultCompactionStrategy`],
//!   [`SelectiveToolCallCompactionStrategy`], [`SummarizationStrategy`], and [`TokenBudgetComposedStrategy`] and
//!   [`ContextWindowCompactionStrategy`], which join several steps.
//! - [`Trigger`]: a condition that says when a strategy starts and when it has done enough. [`run_when`] gives one to any strategy.
//! - [`from_groups`]: a strategy of your own as a plain function over [`Groups`].
//! - [`AgentTriggeredCompactionStrategy`]: the model asks for compaction with a tool.
//! - [`CompactionProvider`]: compaction of a loaded context and of a stored history.
//! - [`RequestCounter`]: counts messages, instructions, tools and the schema of the answer, and fits them into a budget.
//!
//! [`MessageList::take_changes`]: agent_framework_core::transcript::MessageList::take_changes

mod annotate;
mod apply;
mod bytes;
mod groups;
mod ids;
mod links;
mod origins;
mod pairs;
mod provider;
mod questions;
pub mod reason;
mod reconcile;
mod request;
mod result_text;
mod scope;
mod size;
mod spans;
mod stored;
mod strategy;
mod summary_text;
mod tally;
mod token_text;
mod trigger;
mod whole;

pub use annotate::{annotate, annotate_from, extend, visible_tokens};
pub use apply::{Outcome, Phase, apply_compaction, apply_compaction_with};
pub use bytes::message_bytes;
pub use groups::{GroupRef, Groups};
pub use links::approval_pairs;
pub use pairs::{CallPair, ContentPlace, call_result_pairs, new_requests};
pub use provider::CompactionProvider;
pub use questions::open_approvals;
pub use request::{OverBudget, RequestCounter, RequestTokens, check_history_is_local};
pub use spans::{Span, group_messages};
pub use strategy::{
    AgentTriggeredCompactionStrategy, CONSUMED_KEY, ConditionalStrategy,
    ContextWindowCompactionStrategy, DEFAULT_SUMMARIZATION_PROMPT, GroupStrategy,
    SKILL_CONTEXT_NAME_KEY, SKILL_UNLOAD_SELECTION_KEY, SelectiveToolCallCompactionStrategy,
    SlidingWindowStrategy, SummarizationStrategy, SummaryInput, TokenBudgetComposedStrategy,
    ToolResultCompactionStrategy, TruncationStrategy, UnloadSkillsCompactionStrategy, from_groups,
    run_when, select_summary_input,
};
pub use summary_text::message_line;
pub use token_text::token_text;
pub use trigger::Trigger;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
