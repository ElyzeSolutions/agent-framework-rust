//! Evaluations: is the answer of an agent good?
//!
//! - [`EvalItem`]: one question with its answer, as a conversation. A [`ConversationSplitter`] says where the answer starts.
//! - [`AgentEvaluation`]: asks an agent test questions and scores the answers.
//! - [`WorkflowEvaluation`]: does the same with a workflow, for each of its agents and for its output.
//! - [`Evaluator`]: scores items. A service can do it, or this program.
//! - [`LocalEvaluator`]: scores items in this program with [`Check`]s. Some are here, for example [`keyword_check`].
//! - [`EvalResults`]: what an evaluator says. It has tests for a build that must fail when an answer is bad.

mod agent;
mod answer;
mod check;
mod checks;
mod error;
mod evaluator;
mod evaluators;
mod expected;
mod gate;
mod item;
mod local;
mod results;
mod score;
mod split;
mod status;
mod stop;
mod tool_calls;
mod workflow;

pub use agent::{AgentEvaluation, EvalCase};
pub use check::{Check, CheckResult, IntoCheckResult};
pub use checks::{
    Case, ToolMatch, any_tool_called_check, contains_expected_check, has_image_check,
    keyword_check, non_empty_check, tool_called_check,
};
pub use error::EvalNotPassed;
pub use evaluator::{EvalContext, Evaluator};
pub use evaluators::Evaluators;
pub use expected::ExpectedToolCall;
pub use gate::Gate;
pub use item::EvalItem;
pub use local::LocalEvaluator;
pub use results::{EvalResults, ResultCounts};
pub use score::{EvalItemResult, EvalScoreResult, GeneratedEvaluatorRef, RubricScore};
pub use split::{ConversationSplit, ConversationSplitter};
pub use status::{ItemStatus, RunStatus};
pub use tool_calls::{tool_call_args_match, tool_calls_present};
pub use workflow::{WorkflowCase, WorkflowEvaluation, agent_items, overall_item};
