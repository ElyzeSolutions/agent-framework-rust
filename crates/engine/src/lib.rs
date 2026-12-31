//! The tool loop: it asks a model, runs the tools that the model calls, and asks again, until there is an answer.
//!
//! [`ToolLoop::run`] is the one entry. The whole answer and the stream of updates come from the same code: one `async` function that
//! sends updates to an emitter. Each step of a round is a small module.
//!
//! | Module | Step |
//! | --- | --- |
//! | `drive` | The order of the steps of a run |
//! | `run` | The state of one run in memory |
//! | `limits`, `budget` | When the model must answer without tools, and the counters that survive a pause |
//! | `model` | One model call: the chain of chat middleware, compaction, the client, and the read of the answer |
//! | `batch` | The calls of one answer: sort them, run them side by side, make their results |
//! | `fold` | Results and pauses go into the conversation |
//! | `approvals` | Before the first model call: the answers of a person. After a batch: what waits for a person |
//! | `recovery` | What the session keeps when a run fails, and the requests that give results to a service |
//! | `late` | Messages that arrive while the run works |
//! | `injection` | Such messages in the session |
//! | `compacted` | What compaction decided about the new messages, for a store |
//! | `chain` | Runs a chain of middleware and gives its reply |

mod approvals;
mod batch;
mod budget;
mod chain;
mod compacted;
mod config;
mod contents;
mod drive;
mod fold;
mod injection;
mod late;
mod layout;
mod limits;
mod model;
mod recovery;
mod request;
mod run;
mod tool_loop;
mod usage;

pub use approvals::pending::{pending_approval_ids, pending_approvals};
pub use config::LoopConfig;
pub use contents::answer_to;
pub use injection::{SessionInbox, enqueue_messages, pending_messages};
pub use recovery::{HeldSaves, STOPPED_ANSWER, SaveGate};
pub use request::{HistoryOwner, LoopAnswer, LoopRequest, LoopStream, RunEnd, RunSession};
pub use tool_loop::ToolLoop;

/// The inside of the loop, for the other crates of this repository. They have no promise: each release can change or remove them.
#[doc(hidden)]
pub use approvals::pending::{
    bind_approval, collected_approval_ids, queued_approval_ids, waiting_host_calls,
};
#[doc(hidden)]
pub use chain::{Replies, run_middleware, run_until_stopped};
#[doc(hidden)]
pub use recovery::{
    CallHistory, HeldAnswer, HeldTurn, LOCAL_HISTORY_CONVERSATION, NamedMessages, RequestKeys,
    RunInput, SaveEachCall, SavedCall, StoppedRun, held_run_saved, is_stopped_by_person, run_saved,
    stopped_messages,
};

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
