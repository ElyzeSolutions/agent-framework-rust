//! Finds mistakes in a graph before it runs.

use std::collections::{BTreeSet, HashMap, HashSet};

use agent_framework_core::types::Result;
use tracing::{debug, info, warn};

use super::{Designation, Edge, EdgeGroup, EdgeGroupKind, GraphProblem, WorkflowGraph, list};
use crate::DataType;

impl WorkflowGraph {
    /// Checks the graph and the choice of its outputs.
    ///
    /// # Errors
    ///
    /// The first mistake, as [`GraphProblem`] in the details of the error.
    pub fn validate(&self, designation: &Designation) -> Result<()> {
        self.find_problem(designation)
            .map_or(Ok(()), |problem| Err(problem.into_error()))
    }

    fn find_problem(&self, designation: &Designation) -> Option<GraphProblem> {
        self.start_problem()
            .or_else(|| self.double_edge())
            .or_else(|| self.wrong_types())
            .or_else(|| self.unreachable())
            .or_else(|| {
                self.report_loops();
                self.report_ends();
                self.wrong_outputs(designation)
            })
    }

    fn edges(&self) -> impl Iterator<Item = &Edge> {
        self.groups().iter().flat_map(EdgeGroup::edges)
    }

    fn start_problem(&self) -> Option<GraphProblem> {
        let start = self.start_id();
        let known = self.executor(start).is_some();
        let mut edges = self.edges().peekable();
        let has_edge = edges.peek().is_none()
            || edges.any(|edge| edge.source_id() == start || edge.target_id() == start);
        (!known || !has_edge).then(|| {
            let text = format!("Start executor '{start}' is not present in the workflow graph");
            GraphProblem::Connectivity(text)
        })
    }

    fn double_edge(&self) -> Option<GraphProblem> {
        let mut seen = HashSet::new();
        self.edges()
            .find(|edge| !seen.insert((edge.source_id(), edge.target_id())))
            .map(|edge| GraphProblem::EdgeDuplication { edge_id: edge.id() })
    }

    fn wrong_types(&self) -> Option<GraphProblem> {
        self.groups()
            .iter()
            .filter(|group| !matches!(group.kind(), EdgeGroupKind::Internal))
            .flat_map(|group| {
                let joined = matches!(group.kind(), EdgeGroupKind::FanIn);
                group.edges().iter().map(move |edge| (edge, joined))
            })
            .find_map(|(edge, joined)| self.check_types(edge, joined))
    }

    fn check_types(&self, edge: &Edge, joined: bool) -> Option<GraphProblem> {
        let (source_id, target_id) = (edge.source_id(), edge.target_id());
        let (Some(source), Some(target)) = (self.executor(source_id), self.executor(target_id))
        else {
            let text = format!(
                "Edge '{}' has an executor that is not in the graph",
                edge.id()
            );
            return Some(GraphProblem::Connectivity(text));
        };
        let (source_types, target_types) = (source.output_types(), target.input_types());
        if source_types.is_empty() {
            warn!(
                "Executor '{source_id}' has no output types. Type compatibility validation is skipped for edges from this \
                 executor. Consider adding types to the `Context` of its handlers."
            );
            return None;
        }
        if target_types.is_empty() {
            warn!(
                "Executor '{target_id}' has no input types. Type compatibility validation is skipped for edges to this executor."
            );
            return None;
        }
        let mut pairs = Vec::new();
        for sent in &source_types {
            let sent = if joined {
                DataType::list(sent.clone())
            } else {
                sent.clone()
            };
            pairs.extend(
                target_types
                    .iter()
                    .filter(|taken| sent.fits(taken))
                    .map(|taken| format!("{sent} -> {taken}")),
            );
        }
        if pairs.is_empty() {
            return Some(GraphProblem::TypeCompatibility {
                source_id: source_id.to_owned(),
                target_id: target_id.to_owned(),
                source_types,
                target_types,
            });
        }
        // Safe in a log: `list` gives the names of types.
        debug!(
            "Type compatibility validated for edge '{source_id}' -> '{target_id}'. Compatible type pairs: {}",
            list(&pairs)
        );
        None
    }

    fn unreachable(&self) -> Option<GraphProblem> {
        let start = self.start_id();
        let mut targets: HashMap<&str, Vec<&str>> = HashMap::new();
        for edge in self.edges() {
            let own = targets.entry(edge.source_id()).or_default();
            own.push(edge.target_id());
        }
        let mut next = vec![start];
        let mut reached = HashSet::new();
        while let Some(id) = next.pop() {
            if reached.insert(id) {
                next.extend(targets.remove(id).unwrap_or_default());
            }
        }
        let missing: BTreeSet<&str> = self
            .executors()
            .iter()
            .map(crate::Executor::id)
            .filter(|id| !reached.contains(id))
            .collect();
        (!missing.is_empty()).then(|| {
            GraphProblem::Connectivity(format!(
                "The following executors are unreachable from the start executor '{start}': {}. This may indicate a \
                 disconnected workflow graph.",
                list(missing)
            ))
        })
    }

    fn report_loops(&self) {
        for edge in self
            .edges()
            .filter(|edge| edge.source_id() == edge.target_id())
        {
            warn!(
                "Self-loop detected: Executor '{}' connects to itself. This may cause infinite recursion if not properly handled \
                 with conditions.",
                edge.source_id()
            );
        }
    }

    fn report_ends(&self) {
        let sources: HashSet<&str> = self.edges().map(Edge::source_id).collect();
        let ends: BTreeSet<&str> = self
            .executors()
            .iter()
            .map(crate::Executor::id)
            .filter(|id| !sources.contains(id))
            .collect();
        if !ends.is_empty() {
            // Safe in a log: `list` gives the names of executors.
            info!(
                "Dead-end executors detected (no outgoing edges): {}. Verify these are intended as final nodes in the workflow.",
                list(ends)
            );
        }
    }

    fn wrong_outputs(&self, designation: &Designation) -> Option<GraphProblem> {
        let none = BTreeSet::new();
        let outputs = designation.outputs.as_ref().unwrap_or(&none);
        let both: Vec<&String> = outputs.intersection(&designation.intermediates).collect();
        if !both.is_empty() {
            let text = "Executors cannot be both output and intermediate designated";
            return Some(GraphProblem::Outputs(format!("{text}: {}", list(both))));
        }
        let chosen = outputs.iter().map(|id| ("Output", id));
        let progress = designation.intermediates.iter();
        chosen
            .chain(progress.map(|id| ("Intermediate", id)))
            .find_map(|(kind, id)| match self.executor(id) {
                None => Some(format!(
                    "{kind} executor '{id}' is not present in the workflow graph"
                )),
                Some(executor) if executor.workflow_output_types().is_empty() => Some(format!(
                    "{kind} executor '{id}' must have output types defined."
                )),
                Some(_) => None,
            })
            .map(GraphProblem::Outputs)
    }
}
