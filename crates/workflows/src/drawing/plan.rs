//! What there is to draw.

use std::collections::HashSet;

use super::names::{Key, Kind};
use crate::graph::sha256;
use crate::{Edge, EdgeGroup, EdgeGroupKind, WorkflowGraph};

/// One workflow, with the workflows inside of it.
pub(super) struct Level<'a> {
    /// The ids of the executors around this workflow, the outermost one first.
    pub path: Vec<&'a str>,
    pub graph: &'a WorkflowGraph,
    pub joins: Vec<Join<'a>>,
    pub lines: Vec<Line<'a>>,
    /// The workflows in executors of this one.
    pub inner: Vec<Self>,
}

/// The place where several sources wait for each other.
pub(super) struct Join<'a> {
    pub id: String,
    pub sources: Vec<&'a str>,
    pub target: &'a str,
    pub label: Option<&'a str>,
}

/// An arrow between two nodes.
pub(super) struct Line<'a> {
    pub source: &'a str,
    /// The source is the outside, and not an executor.
    pub is_internal: bool,
    pub target: &'a str,
    pub is_conditional: bool,
    pub label: Option<&'a str>,
}

impl<'a> Level<'a> {
    pub(super) fn of(graph: &'a WorkflowGraph, with_internal: bool) -> Self {
        Self::at(Vec::new(), graph, with_internal)
    }

    fn at(path: Vec<&'a str>, graph: &'a WorkflowGraph, with_internal: bool) -> Self {
        let mut joins = Vec::new();
        let mut lines = Vec::new();
        let mut known = HashSet::new();
        for group in graph.groups() {
            match group.kind() {
                EdgeGroupKind::FanIn => {
                    // Two joins of the same executors look the same.
                    let join = join(group);
                    joins.extend(join.filter(|join| known.insert(join.id.clone())));
                }
                EdgeGroupKind::Internal if !with_internal => {}
                kind => {
                    let is_internal = matches!(kind, EdgeGroupKind::Internal);
                    lines.extend(group.edges().iter().map(|edge| Line {
                        source: edge.source_id(),
                        is_internal,
                        target: edge.target_id(),
                        is_conditional: edge.condition().is_some(),
                        label: group.label(),
                    }));
                }
            }
        }
        let inner = graph.executors().iter().filter_map(|executor| {
            let workflow = executor.workflow()?;
            let mut path = path.clone();
            path.push(executor.id());
            Some(Self::at(path, workflow.graph(), with_internal))
        });
        let inner = inner.collect();
        Self {
            path,
            graph,
            joins,
            lines,
            inner,
        }
    }

    /// The key of a node of this workflow.
    pub(super) fn key(&self, kind: Kind, id: &str) -> Key {
        let mut path: Vec<String> = self.path.iter().map(|&one| one.to_owned()).collect();
        path.push(id.to_owned());
        Key { kind, path }
    }

    /// The key of the box around this workflow. The outermost workflow has none.
    pub(super) fn own_key(&self) -> Option<Key> {
        let path: Vec<String> = self.path.iter().map(|&one| one.to_owned()).collect();
        let kind = Kind::Box;
        (!path.is_empty()).then_some(Key { kind, path })
    }

    /// The keys of all nodes and boxes, also of the workflows inside.
    pub(super) fn keys(&self) -> Vec<Key> {
        let mut keys: Vec<Key> = self.own_key().into_iter().collect();
        let executors = self.graph.executors().iter();
        keys.extend(executors.map(|one| self.key(Kind::Executor, one.id())));
        let internal = self.lines.iter().filter(|line| line.is_internal);
        keys.extend(internal.map(|line| self.key(Kind::Internal, line.source)));
        keys.extend(self.joins.iter().map(|join| self.key(Kind::Join, &join.id)));
        keys.extend(self.inner.iter().flat_map(Self::keys));
        keys
    }

    /// The key of the source of a line.
    pub(super) fn source(&self, line: &Line<'_>) -> Key {
        let kind = if line.is_internal {
            Kind::Internal
        } else {
            Kind::Executor
        };
        self.key(kind, line.source)
    }
}

fn join(group: &EdgeGroup) -> Option<Join<'_>> {
    let target = group.edges().first()?.target_id();
    let mut sources: Vec<_> = group.edges().iter().map(Edge::source_id).collect();
    sources.sort_unstable();
    let hash = sha256(&format!("{target}|{}", sources.join("|")));
    let digest = hash.get(..8).unwrap_or_default();
    Some(Join {
        id: format!("fan_in::{target}::{digest}"),
        sources,
        target,
        label: group.label(),
    })
}
