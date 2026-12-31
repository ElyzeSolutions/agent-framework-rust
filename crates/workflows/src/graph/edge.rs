//! Edges, and groups of edges that work together.

use agent_framework_core::types::{Error, ErrorKind, Result};
use serde_json::{Value, json};
use tracing::warn;

use super::{Condition, Selection};
use crate::internal_source;

/// A way from one executor to another one.
#[derive(Debug, Clone)]
pub struct Edge {
    source_id: String,
    target_id: String,
    condition: Option<Condition>,
}

impl Edge {
    /// An edge between two executors.
    ///
    /// # Errors
    ///
    /// An id is empty.
    pub fn new(
        source_id: impl Into<String>,
        target_id: impl Into<String>,
        condition: Option<Condition>,
    ) -> Result<Self> {
        let edge = Self {
            source_id: source_id.into(),
            target_id: target_id.into(),
            condition,
        };
        if edge.source_id.is_empty() {
            return Err(invalid("Edge source_id must be a non-empty string"));
        }
        if edge.target_id.is_empty() {
            return Err(invalid("Edge target_id must be a non-empty string"));
        }
        Ok(edge)
    }

    /// The id: `source->target`.
    #[must_use]
    pub fn id(&self) -> String {
        format!("{}->{}", self.source_id, self.target_id)
    }

    /// The executor at the begin.
    #[must_use]
    pub fn source_id(&self) -> &str {
        &self.source_id
    }

    /// The executor at the end.
    #[must_use]
    pub fn target_id(&self) -> &str {
        &self.target_id
    }

    /// The condition of the edge.
    #[must_use]
    pub fn condition(&self) -> Option<&Condition> {
        self.condition.as_ref()
    }

    /// True when a message goes along this edge.
    ///
    /// # Errors
    ///
    /// The code of the condition failed.
    pub async fn is_open(&self, data: &crate::DataValue) -> Result<bool> {
        match &self.condition {
            Some(condition) => condition.is_true(data).await,
            None => Ok(true),
        }
    }

    /// The description of the edge.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let mut json = json!({"source_id": self.source_id, "target_id": self.target_id});
        if let (Some(condition), Value::Object(fields)) = (&self.condition, &mut json) {
            fields.insert("condition_name".to_owned(), condition.name().into());
        }
        json
    }
}

/// One branch of a switch.
#[derive(Debug, Clone)]
pub enum SwitchCase {
    /// The branch for messages that fit the condition.
    Case {
        /// The condition.
        condition: Condition,
        /// The executor of the branch.
        target_id: String,
    },
    /// The branch for all other messages.
    Default {
        /// The executor of the branch.
        target_id: String,
    },
}

impl SwitchCase {
    /// The executor of the branch.
    #[must_use]
    pub fn target_id(&self) -> &str {
        match self {
            Self::Case { target_id, .. } | Self::Default { target_id } => target_id,
        }
    }

    fn to_json(&self) -> Value {
        match self {
            Self::Case {
                condition,
                target_id,
            } => {
                json!({"type": "Case", "condition_name": condition.name(), "target_id": target_id})
            }
            Self::Default { target_id } => json!({"type": "Default", "target_id": target_id}),
        }
    }
}

/// How a group of edges works.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum EdgeGroupKind {
    /// One edge.
    Single,
    /// One source, several targets at the same time. A selection can choose some of them for each message.
    FanOut(Option<Selection>),
    /// Several sources, one target. The target gets one list when each source has sent something.
    FanIn,
    /// One source, several targets. The first branch that fits gets the message.
    Switch(Vec<SwitchCase>),
    /// The way into an executor from outside of the graph. Each executor has one.
    Internal,
}

/// Edges that work together.
#[derive(Debug, Clone)]
pub struct EdgeGroup {
    id: String,
    label: Option<String>,
    kind: EdgeGroupKind,
    edges: Vec<Edge>,
}

impl EdgeGroup {
    fn new(kind: EdgeGroupKind, edges: Vec<Edge>) -> Self {
        let mut group = Self {
            id: String::new(),
            label: None,
            kind,
            edges,
        };
        group.id = format!("{}/{}", group.kind_name(), uuid::Uuid::new_v4());
        group
    }

    /// One edge.
    ///
    /// # Errors
    ///
    /// An id is empty.
    pub fn single(
        source_id: impl Into<String>,
        target_id: impl Into<String>,
        condition: Option<Condition>,
    ) -> Result<Self> {
        let edge = Edge::new(source_id, target_id, condition)?;
        Ok(Self::new(EdgeGroupKind::Single, vec![edge]))
    }

    /// One source and at least two targets.
    ///
    /// # Errors
    ///
    /// There are fewer than two targets, or an id is empty.
    pub fn fan_out<T: Into<String>>(
        source_id: &str,
        target_ids: impl IntoIterator<Item = T>,
        selection: Option<Selection>,
    ) -> Result<Self> {
        let edges = target_ids
            .into_iter()
            .map(|target| Edge::new(source_id, target, None))
            .collect::<Result<Vec<_>>>()?;
        if edges.len() < 2 {
            return Err(invalid(
                "FanOutEdgeGroup must contain at least two targets.",
            ));
        }
        Ok(Self::new(EdgeGroupKind::FanOut(selection), edges))
    }

    /// At least two sources and one target.
    ///
    /// # Errors
    ///
    /// There are fewer than two sources, or an id is empty.
    pub fn fan_in<T: Into<String>>(
        source_ids: impl IntoIterator<Item = T>,
        target_id: &str,
    ) -> Result<Self> {
        let edges = source_ids
            .into_iter()
            .map(|source| Edge::new(source, target_id, None))
            .collect::<Result<Vec<_>>>()?;
        if edges.len() < 2 {
            return Err(invalid("FanInEdgeGroup must contain at least two sources."));
        }
        Ok(Self::new(EdgeGroupKind::FanIn, edges))
    }

    /// One source and at least two branches. Exactly one branch is the default. Two branches can have the same target.
    ///
    /// # Errors
    ///
    /// The number of branches or defaults is wrong, or an id is empty.
    pub fn switch(source_id: &str, cases: Vec<SwitchCase>) -> Result<Self> {
        if cases.len() < 2 {
            return Err(invalid(
                "SwitchCaseEdgeGroup must contain at least two cases (including the default case).",
            ));
        }
        let is_default = |case: &&SwitchCase| matches!(case, SwitchCase::Default { .. });
        if cases.iter().filter(is_default).count() != 1 {
            return Err(invalid(
                "SwitchCaseEdgeGroup must contain exactly one default case.",
            ));
        }
        if !cases.last().as_ref().is_some_and(is_default) {
            warn!(
                "Default case in the switch-case edge group is not the last case. The cases after it are never asked."
            );
        }
        let mut edges: Vec<Edge> = Vec::with_capacity(cases.len());
        for case in &cases {
            if !edges.iter().any(|edge| edge.target_id == case.target_id()) {
                edges.push(Edge::new(source_id, case.target_id(), None)?);
            }
        }
        Ok(Self::new(EdgeGroupKind::Switch(cases), edges))
    }

    /// The way into an executor from outside.
    ///
    /// # Errors
    ///
    /// The id is empty.
    pub fn internal(executor_id: &str) -> Result<Self> {
        let edge = Edge::new(internal_source(executor_id), executor_id, None)?;
        Ok(Self::new(EdgeGroupKind::Internal, vec![edge]))
    }

    /// The id: the kind and a random part.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// How the group works.
    #[must_use]
    pub fn kind(&self) -> &EdgeGroupKind {
        &self.kind
    }

    /// The name of the kind in descriptions and checkpoints.
    #[must_use]
    pub fn kind_name(&self) -> &'static str {
        match self.kind {
            EdgeGroupKind::Single => "SingleEdgeGroup",
            EdgeGroupKind::FanOut(_) => "FanOutEdgeGroup",
            EdgeGroupKind::FanIn => "FanInEdgeGroup",
            EdgeGroupKind::Switch(_) => "SwitchCaseEdgeGroup",
            EdgeGroupKind::Internal => "InternalEdgeGroup",
        }
    }

    /// The edges.
    #[must_use]
    pub fn edges(&self) -> &[Edge] {
        &self.edges
    }

    /// All sources, each one once.
    #[must_use]
    pub fn source_ids(&self) -> Vec<&str> {
        unique(self.edges.iter().map(Edge::source_id))
    }

    /// All targets, each one once.
    #[must_use]
    pub fn target_ids(&self) -> Vec<&str> {
        unique(self.edges.iter().map(Edge::target_id))
    }

    /// The description of the group.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let edges: Vec<Value> = self.edges.iter().map(Edge::to_json).collect();
        let mut json = json!({"id": self.id, "type": self.kind_name(), "edges": edges});
        if let Value::Object(fields) = &mut json {
            match &self.kind {
                EdgeGroupKind::FanOut(selection) => {
                    let name = selection.as_ref().map(Selection::name);
                    fields.insert("selection_func_name".to_owned(), name.into());
                }
                EdgeGroupKind::Switch(cases) => {
                    fields.insert("selection_func_name".to_owned(), Value::Null);
                    let cases = cases.iter().map(SwitchCase::to_json).collect();
                    fields.insert("cases".to_owned(), Value::Array(cases));
                }
                EdgeGroupKind::Single | EdgeGroupKind::FanIn | EdgeGroupKind::Internal => {}
            }
        }
        if let (Some(label), Value::Object(fields)) = (&self.label, &mut json) {
            fields.insert("label".to_owned(), label.as_str().into());
        }
        json
    }

    /// The text at the edges in a drawing.
    #[must_use]
    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }

    pub(super) fn set_label(&mut self, label: String) {
        self.label = Some(label);
    }
}

fn unique<'a>(ids: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut found = Vec::new();
    for id in ids {
        if !found.contains(&id) {
            found.push(id);
        }
    }
    found
}

fn invalid(message: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, message)
}
