//! Why a message is hidden. The texts are in stored histories, so they never change.

/// The list was too long.
pub const TRUNCATION: &str = "truncation";
/// Only the newest groups stay.
pub const SLIDING_WINDOW: &str = "sliding_window";
/// An old call with its results.
pub const TOOL_CALL: &str = "tool_call_compaction";
/// A short text has the results of the call.
pub const TOOL_RESULT: &str = "tool_result_compaction";
/// A model wrote a summary.
pub const SUMMARIZED: &str = "summarized";
/// No strategy reached the budget.
pub const TOKEN_BUDGET: &str = "token_budget_fallback";
/// No strategy reached the budget, also without all other groups. The group has instructions.
pub const TOKEN_BUDGET_STRICT: &str = "token_budget_fallback_strict";
/// The model does not need the skill any more.
pub const SKILL_UNLOAD: &str = "skill_unload";
/// The call that asked for compaction.
pub const TRIGGER: &str = "agent_compaction_trigger";
