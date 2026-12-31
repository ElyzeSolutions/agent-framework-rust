//! What can be wrong with a graph.

use std::fmt;

use agent_framework_core::types::{Error, ErrorKind};

use super::list;
use crate::DataType;

/// A mistake in a graph. The error of [`WorkflowBuilder::build`](crate::WorkflowBuilder::build) has it as detail.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum GraphProblem {
    /// Two edges between the same executors.
    EdgeDuplication {
        /// The id of the edge.
        edge_id: String,
    },
    /// Two different executors with one id.
    ExecutorDuplication {
        /// The id.
        executor_id: String,
    },
    /// The target of an edge takes nothing that its source sends.
    TypeCompatibility {
        /// The executor at the begin.
        source_id: String,
        /// The executor at the end.
        target_id: String,
        /// What the source sends.
        source_types: Vec<DataType>,
        /// What the target takes.
        target_types: Vec<DataType>,
    },
    /// An executor cannot get a message.
    Connectivity(String),
    /// The choice of the outputs does not fit the graph.
    Outputs(String),
}

impl GraphProblem {
    /// The name of the kind of mistake.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::EdgeDuplication { .. } => "EDGE_DUPLICATION",
            Self::ExecutorDuplication { .. } => "EXECUTOR_DUPLICATION",
            Self::TypeCompatibility { .. } => "TYPE_COMPATIBILITY",
            Self::Connectivity(_) => "GRAPH_CONNECTIVITY",
            Self::Outputs(_) => "OUTPUT_VALIDATION",
        }
    }

    pub(super) fn into_error(self) -> Error {
        Error::new(ErrorKind::WorkflowValidation, self.to_string()).with_detail(self)
    }
}

impl fmt::Display for GraphProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] ", self.kind())?;
        match self {
            Self::EdgeDuplication { edge_id } => write!(
                f,
                "Duplicate edge detected: {edge_id}. Each edge in the workflow must be unique."
            ),
            Self::ExecutorDuplication { executor_id } => write!(
                f,
                "Duplicate executor ID '{executor_id}' detected in workflow."
            ),
            Self::TypeCompatibility {
                source_id,
                target_id,
                source_types,
                target_types,
            } => write!(
                f,
                "Type incompatibility between executors '{source_id}' -> '{target_id}'. Source executor outputs types {} but \
                 target executor can only handle types {}.",
                list(source_types),
                list(target_types)
            ),
            Self::Connectivity(text) | Self::Outputs(text) => f.write_str(text),
        }
    }
}
