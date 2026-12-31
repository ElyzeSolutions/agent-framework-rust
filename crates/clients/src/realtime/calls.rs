//! The calls that wait and the ones that run.

use std::collections::VecDeque;
use std::sync::Arc;
use std::task::{Context, Poll};

use agent_framework_core::types::FunctionCall;
use agent_framework_core::{BoxFuture, Execution, RunControl, Tool};
use futures_util::StreamExt as _;
use futures_util::stream::FuturesUnordered;

use super::call::{self, End};
use super::session::Shared;

/// A call that waits for its place.
pub(super) struct Waiting {
    pub(super) call: FunctionCall,
    pub(super) tool: Tool,
    pub(super) round: u32,
}

/// A call that ended.
pub(super) struct Ended {
    pub(super) end: End,
    pub(super) round: u32,
    /// The tool wants the model to answer now.
    pub(super) wants_answer: bool,
}

pub(super) struct Calls {
    waiting: VecDeque<Waiting>,
    running: FuturesUnordered<BoxFuture<'static, Ended>>,
    is_parallel: bool,
    /// The tool that runs now runs alone.
    is_alone: bool,
}

impl Calls {
    pub(super) fn new(is_parallel: bool) -> Self {
        Self {
            waiting: VecDeque::new(),
            running: FuturesUnordered::new(),
            is_parallel,
            is_alone: false,
        }
    }

    pub(super) fn push(&mut self, call: Waiting) {
        self.waiting.push_back(call);
    }

    /// True when no call waits and none runs.
    pub(super) fn is_empty(&self) -> bool {
        self.waiting.is_empty() && self.running.is_empty()
    }

    /// Starts each call that has a place now. The first one always has a place when no other runs.
    pub(super) fn start(&mut self, shared: &Arc<Shared>) {
        while let Some(next) = self.waiting.pop_front() {
            let is_exclusive = next.tool.spec().execution == Execution::Exclusive;
            let is_blocked = self.is_alone || is_exclusive || !self.is_parallel;
            if is_blocked && !self.running.is_empty() {
                self.waiting.push_front(next);
                return;
            }
            self.is_alone = is_exclusive;
            self.running.push(Box::pin(run(Arc::clone(shared), next)));
        }
    }

    /// The next call that ends. Without a call that runs, nothing wakes the task.
    pub(super) fn poll_ended(&mut self, context: &mut Context<'_>) -> Poll<Option<Ended>> {
        self.running.poll_next_unpin(context)
    }
}

async fn run(shared: Arc<Shared>, waiting: Waiting) -> Ended {
    let Waiting { call, tool, round } = waiting;
    let control = RunControl::default();
    let end = call::run(shared, call, tool, control.clone()).await;
    Ended {
        end,
        round,
        wants_answer: control.requested().is_some(),
    }
}
