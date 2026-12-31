//! What one node of a workflow tells the next one.

use std::collections::BTreeSet;

use agent_framework_workflows::{Condition, DataType, WorkflowData};
use serde::{Deserialize, Serialize};

/// The message between two nodes. All other data is in the state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub(crate) enum Step {
    /// The action is done.
    Done,
    /// The branch that fits. Nothing: no condition is true.
    Branch {
        /// The number of the branch, from 0.
        index: Option<usize>,
    },
    /// The loop has one more item, or it is over.
    Loop {
        /// True when the variables of the loop have the next item.
        has_next: bool,
    },
    /// Leaves the loop.
    Break,
    /// Goes to the next item.
    Continue,
}

impl WorkflowData for Step {
    fn data_type() -> DataType {
        DataType::named("declarative_step")
    }
}

/// Which messages an edge lets through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum When {
    Always,
    /// The branches of a condition. `None` is the one without a condition.
    Branches(BTreeSet<Option<usize>>),
    HasNext(bool),
}

impl When {
    pub(super) fn branch(index: Option<usize>) -> Self {
        Self::Branches(BTreeSet::from([index]))
    }

    /// Lets the messages of both through. Two edges between the same nodes become one.
    pub(super) fn or(self, other: Self) -> Self {
        match (self, other) {
            (Self::Branches(mut own), Self::Branches(more)) => {
                own.extend(more);
                Self::Branches(own)
            }
            (own, other) if own == other => own,
            _ => Self::Always,
        }
    }

    fn fits(&self, step: Step) -> bool {
        match (self, step) {
            (Self::Always, _) => true,
            (Self::Branches(wanted), Step::Branch { index }) => wanted.contains(&index),
            (Self::HasNext(wanted), Step::Loop { has_next }) => has_next == *wanted,
            _ => false,
        }
    }

    /// The name for a drawing and for the fingerprint of the graph.
    fn name(&self) -> String {
        match self {
            Self::Always => "always".to_owned(),
            Self::Branches(wanted) => {
                let names = wanted.iter().map(|index| match index {
                    Some(index) => format!("branch {index}"),
                    None => "else".to_owned(),
                });
                names.collect::<Vec<_>>().join(" or ")
            }
            Self::HasNext(true) => "next item".to_owned(),
            Self::HasNext(false) => "end of loop".to_owned(),
        }
    }

    /// The condition of the graph. Nothing: each message goes through.
    pub(super) fn condition(&self) -> Option<Condition> {
        if *self == Self::Always {
            return None;
        }
        let when = self.clone();
        Some(Condition::new(self.name(), move |step: &Step| {
            when.fits(*step)
        }))
    }
}
