//! Evaluations: is the answer of an agent good?
//!
//! - [`EvalItem`]: one question with its answer, as a conversation. A [`ConversationSplitter`] says where the answer starts.
//! - [`Evaluator`]: scores items. A service can do it, or this program.
//! - [`EvalResults`]: what an evaluator says. It has tests for a build that must fail when an answer is bad.

mod answer;
mod error;
mod evaluator;
mod expected;
mod gate;
mod item;
mod results;
mod score;
mod split;
mod status;

pub use error::EvalNotPassed;
pub use evaluator::{EvalContext, Evaluator};
pub use expected::ExpectedToolCall;
pub use gate::Gate;
pub use item::EvalItem;
pub use results::{EvalResults, ResultCounts};
pub use score::{EvalItemResult, EvalScoreResult, GeneratedEvaluatorRef, RubricScore};
pub use split::{ConversationSplit, ConversationSplitter};
pub use status::{ItemStatus, RunStatus};
