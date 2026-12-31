//! Nodes and edges before the workflow is built.

use std::collections::{HashMap, HashSet};

use agent_framework_core::types::Result;
use agent_framework_workflows::{Executor, Workflow, WorkflowBuilder};

use crate::workflow::definition::failure;
use crate::workflow::step::When;

/// A graph with at most one edge from one node to another.
#[derive(Default)]
pub(super) struct Graph {
    nodes: Vec<Executor>,
    index: HashMap<String, usize>,
    edges: Vec<(usize, usize, When)>,
    /// The place of an edge in `edges`.
    pairs: HashMap<(usize, usize), usize>,
}

impl Graph {
    /// Adds a node. The ids are unique already.
    pub(super) fn add(&mut self, node: Executor) {
        self.index.insert(node.id().to_owned(), self.nodes.len());
        self.nodes.push(node);
    }

    pub(super) fn has(&self, id: &str) -> bool {
        self.index.contains_key(id)
    }

    pub(super) fn ids(&self) -> impl Iterator<Item = &str> {
        self.nodes.iter().map(Executor::id)
    }

    /// Adds an edge between two nodes of the graph. A second one between the same nodes makes the first one wider.
    pub(super) fn connect(&mut self, source: &str, target: &str, when: When) {
        let (Some(&source), Some(&target)) = (self.index.get(source), self.index.get(target))
        else {
            return;
        };
        let place = *self
            .pairs
            .entry((source, target))
            .or_insert(self.edges.len());
        match self.edges.get_mut(place) {
            Some((_, _, before)) => {
                *before = std::mem::replace(before, When::Always).or(when);
            }
            None => self.edges.push((source, target, when)),
        }
    }

    /// The nodes that a run can reach.
    fn reached(&self, start: usize) -> HashSet<usize> {
        let mut after: HashMap<usize, Vec<usize>> = HashMap::new();
        for (source, target, _) in &self.edges {
            after.entry(*source).or_default().push(*target);
        }
        let mut reached = HashSet::from([start]);
        let mut open = vec![start];
        while let Some(node) = open.pop() {
            for target in after.get(&node).into_iter().flatten() {
                if reached.insert(*target) {
                    open.push(*target);
                }
            }
        }
        reached
    }

    /// Makes the workflow. A node that no run can reach is left out.
    pub(super) fn build(
        self,
        start: &str,
        settle: impl FnOnce(WorkflowBuilder) -> WorkflowBuilder,
    ) -> Result<Workflow> {
        let first = self.index.get(start).copied().unwrap_or_default();
        let reached = self.reached(first);
        for (index, node) in self.nodes.iter().enumerate() {
            if !reached.contains(&index) && node.kind() != "ForeachNext" {
                tracing::warn!(action = node.id(), "No run can reach this action");
            }
        }
        let start = self.nodes.get(first);
        let start = start.ok_or_else(|| failure("The workflow has no first node"))?;
        let mut builder = settle(WorkflowBuilder::new(start));
        for (source, target, when) in &self.edges {
            let (Some(from), Some(to)) = (self.nodes.get(*source), self.nodes.get(*target)) else {
                continue;
            };
            if !reached.contains(source) {
                continue;
            }
            builder = match when.condition() {
                Some(condition) => builder.edge_when(from, to, condition),
                None => builder.edge(from, to),
            };
        }
        builder.build()
    }
}
