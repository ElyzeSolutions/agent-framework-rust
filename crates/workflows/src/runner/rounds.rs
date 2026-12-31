//! Round after round, until no message waits.

use std::task::Poll;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, Emitter};
use tracing::debug;

use super::{Engine, RunnerContext, all};
use crate::board::Board;
use crate::{RunState, WorkflowEvent, WorkflowMessage};

impl Engine {
    /// Runs all rounds. `after_round` saves the checkpoint.
    pub(crate) async fn run<'a>(
        &self,
        context: &RunnerContext,
        out: &Emitter<WorkflowEvent>,
        after_round: &(dyn Fn() -> BoxFuture<'a, ()> + Send + Sync + 'a),
    ) -> Result<()> {
        self.progress().worked = true;
        forward(context, out).await;
        loop {
            let round = self.progress().iteration + 1;
            if round > self.max_iterations {
                break;
            }
            out.send(WorkflowEvent::SuperstepStarted { iteration: round })
                .await;
            // Also a run that somebody drops in the middle of a round leaves no change.
            let undo = Undo(Some((self, context)));
            let result = self.round(context, out).await;
            let is_halted = context.board.take_halt();
            // The reader sees what happened before the failure.
            forward(context, out).await;
            result?;
            undo.keep();
            self.progress().iteration = round;
            if is_halted {
                self.drop_work(&context.board);
            }
            after_round().await;
            out.send(WorkflowEvent::SuperstepCompleted { iteration: round })
                .await;
            if !context.board.has_messages() {
                return Ok(());
            }
        }
        if context.board.has_messages() {
            let text = format!(
                "Runner did not converge after {} iterations.",
                self.max_iterations
            );
            return Err(Error::new(ErrorKind::WorkflowConvergence, text));
        }
        Ok(())
    }

    /// The run is over, so nothing of it may reach the next one, also not from the workflows inside.
    fn drop_work(&self, board: &Board) {
        board.drop_work();
        self.empty_joins();
        for inner in &self.inner {
            inner.0.engine.progress().status = RunState::Idle;
            inner.0.engine.drop_work(&inner.0.board);
        }
    }

    /// Delivers all messages that wait, and shows events while the executors work.
    async fn round(&self, context: &RunnerContext, out: &Emitter<WorkflowEvent>) -> Result<()> {
        show_while(self.deliver_all(context), context, out).await
    }

    async fn deliver_all(&self, context: &RunnerContext) -> Result<()> {
        let mut sources: Vec<(String, Vec<WorkflowMessage>)> = Vec::new();
        for message in context.take_messages() {
            let source = &message.source_id;
            match sources.iter_mut().find(|(known, _)| known == source) {
                Some((_, messages)) => messages.push(message),
                None => sources.push((source.clone(), vec![message])),
            }
        }
        let mut lanes = Vec::new();
        for (source, messages) in &sources {
            let Some(places) = self.by_source.get(source) else {
                // Safe in a log: `source` is the name of an executor.
                debug!("No outgoing edges found for executor {source}; dropping messages.");
                continue;
            };
            let edges = places.iter().filter_map(|place| self.edges.get(*place));
            lanes.extend(edges.map(|edge| async move {
                // The messages of one source stay in order at each group of edges.
                for message in messages {
                    edge.deliver(message.clone(), context).await?;
                }
                Ok::<_, Error>(())
            }));
        }
        all(lanes).await
    }
}

/// Shows events while executors work. An executor can wait until the reader has its events, so somebody must send them all the time.
pub(crate) async fn show_while(
    work: impl Future<Output = Result<()>>,
    context: &RunnerContext,
    out: &Emitter<WorkflowEvent>,
) -> Result<()> {
    let mut work = std::pin::pin!(work);
    loop {
        // The events come first, so each one reaches the reader before the work goes on.
        forward(context, out).await;
        let step = std::future::poll_fn(|task| {
            if let Poll::Ready(result) = work.as_mut().poll(task) {
                return Poll::Ready(Some(result));
            }
            context.board.poll_event(task).map(|()| None)
        });
        if let Some(result) = step.await {
            return result;
        }
    }
}

async fn forward(context: &RunnerContext, out: &Emitter<WorkflowEvent>) {
    while let Some(event) = context.board.next_event() {
        out.send(event).await;
    }
}

/// Takes back the changes of a round that does not end well: the shared state, and what waits in the joins.
struct Undo<'a>(Option<(&'a Engine, &'a RunnerContext)>);

impl Undo<'_> {
    fn keep(mut self) {
        if let Some((engine, context)) = self.0.take() {
            context.state().commit();
            for edge in &engine.edges {
                edge.join().keep();
            }
        }
    }
}

impl Drop for Undo<'_> {
    fn drop(&mut self) {
        if let Some((engine, context)) = self.0 {
            context.state().discard();
            for edge in &engine.edges {
                edge.join().undo();
            }
        }
    }
}
