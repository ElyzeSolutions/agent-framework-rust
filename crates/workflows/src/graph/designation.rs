//! Which executors give the outputs of the workflow.

use std::collections::BTreeSet;

/// What an output of an executor is for the reader of the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Yielded {
    /// An output of the workflow.
    Output,
    /// Progress in the middle of the workflow.
    Intermediate,
}

/// Sorts the outputs of all executors.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Designation {
    /// The executors whose outputs are outputs of the workflow. `None` means all.
    pub outputs: Option<BTreeSet<String>>,
    /// The executors whose outputs are progress.
    pub intermediates: BTreeSet<String>,
}

impl Designation {
    /// What an output of this executor is. `None` hides it.
    #[must_use]
    pub fn classify(&self, executor_id: &str) -> Option<Yielded> {
        if self.is_output(executor_id) {
            Some(Yielded::Output)
        } else if self.is_intermediate(executor_id) {
            Some(Yielded::Intermediate)
        } else {
            None
        }
    }

    /// True when the outputs of this executor are outputs of the workflow.
    #[must_use]
    pub fn is_output(&self, executor_id: &str) -> bool {
        self.outputs
            .as_ref()
            .is_none_or(|outputs| outputs.contains(executor_id))
    }

    /// True when the outputs of this executor are progress.
    #[must_use]
    pub fn is_intermediate(&self, executor_id: &str) -> bool {
        self.outputs.is_some() && self.intermediates.contains(executor_id)
    }
}

/// The choice of the author, before the graph is complete.
#[derive(Debug, Clone, Default)]
pub(super) enum Choice {
    #[default]
    None,
    List(Vec<super::Node>),
    All,
    /// All executors that are not chosen as output.
    Others,
}
