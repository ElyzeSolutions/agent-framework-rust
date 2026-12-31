//! The same work with Python and with Rust: time, memory and the time of a processor.
//!
//! Each framework works in a process of its own, and the model server is in the process that measures. So the processor time and the
//! memory are those of the framework with its normal HTTP client, and not those of the model. A [`Plan`] says what to do. The
//! process gets it as JSON on stdin and answers with [`Used`].

mod long;
mod measure;
mod plan;
mod report;
mod work;

use serde::{Deserialize, Serialize};

pub use long::stored_conversation;
pub use measure::{Framework, Measured, measure, python, rust};
pub use plan::{Plan, Work, growth, plans};
pub use report::{growth_table, table};
pub use work::work;

/// What one process used for its runs, without the runs to warm up.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Used {
    /// The number of runs.
    pub runs: usize,
    /// The time of all runs.
    pub seconds: f64,
    /// The processor time of all runs.
    pub cpu_seconds: f64,
    /// The mean time from the start of a run to its first text. Only with a stream.
    pub first_text_seconds: Option<f64>,
    /// The most memory of the process at one time, in MB. Only Linux and macOS say it.
    pub peak_mb: Option<f64>,
}
