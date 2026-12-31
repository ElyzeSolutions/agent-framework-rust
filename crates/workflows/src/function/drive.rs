//! Runs the function, saves its checkpoints and finds the moment to pause.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Wake, Waker};

use agent_framework_core::BoxFuture;
use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{Error, Result};
use tokio::sync::oneshot;
use tracing::{info, warn};

use super::place::{Run, Save};
use crate::executor::to_error;
use crate::{BoxError, CheckpointStorage, DataValue, WorkflowCheckpoint, WorkflowEvent};

/// How often work that is always ready can go on after a question.
const PATIENCE: usize = 1000;

pub(super) type Work = BoxFuture<'static, Result<Option<DataValue>, BoxError>>;

/// How the function ended.
pub(super) enum End {
    Done(Option<DataValue>),
    /// A question waits for its answer.
    Paused,
    Failed(Error),
}

struct Saving {
    work: BoxFuture<'static, Result<String>>,
    done: oneshot::Sender<Result<()>>,
}

pub(super) struct Driver {
    run: Arc<Run>,
    work: Option<Work>,
    storage: Option<Arc<dyn CheckpointStorage>>,
    /// The checkpoint that the next one follows.
    last: Option<String>,
    saving: Option<Saving>,
    end: Option<End>,
    relay: Arc<Relay>,
    patience: usize,
}

impl Driver {
    pub(super) fn new(
        run: Arc<Run>,
        work: Work,
        storage: Option<Arc<dyn CheckpointStorage>>,
        last: Option<String>,
    ) -> Self {
        Self {
            run,
            work: Some(work),
            storage,
            last,
            saving: None,
            end: None,
            relay: Arc::default(),
            patience: PATIENCE,
        }
    }

    /// The next event, or `None` at the end of the function.
    pub(super) async fn next(&mut self) -> Option<WorkflowEvent> {
        std::future::poll_fn(|context| self.poll_next(context)).await
    }

    fn poll_next(&mut self, context: &mut Context<'_>) -> Poll<Option<WorkflowEvent>> {
        self.run.lock().waker = Some(context.waker().clone());
        loop {
            if let Some(event) = self.run.lock().events.pop_front() {
                return Poll::Ready(Some(event));
            }
            let saved = self.poll_save(context);
            self.poll_work(context);
            let (more, waits) = {
                let place = self.run.lock();
                (!place.events.is_empty(), !place.saves.is_empty())
            };
            if more || saved || (waits && self.saving.is_none()) {
                continue;
            }
            if self.saving.is_some() {
                return Poll::Pending;
            }
            if self.work.is_none() {
                return Poll::Ready(None);
            }
            if !self.is_quiet() {
                return Poll::Pending;
            }
            self.finish(End::Paused);
        }
    }

    /// True when only an answer from outside can help.
    ///
    /// Steps that run finish first, and everything that is ready goes on. Work outside of a step that waits, for example for a
    /// timer, ends here. It has no kept result, so it runs again with the answer.
    fn is_quiet(&mut self) -> bool {
        let place = self.run.lock();
        if !place.paused || place.is_busy() {
            return false;
        }
        drop(place);
        if self.relay.woken.load(Ordering::Acquire) && self.patience > 0 {
            self.patience -= 1;
            return false;
        }
        true
    }

    fn poll_work(&mut self, context: &Context<'_>) {
        let Some(work) = &mut self.work else {
            return;
        };
        self.relay.follow(context.waker());
        let waker = Waker::from(Arc::clone(&self.relay));
        let result = match work.as_mut().poll(&mut Context::from_waker(&waker)) {
            Poll::Pending => return,
            Poll::Ready(result) => result,
        };
        let paused = self.run.lock().paused;
        self.finish(match result {
            Err(error) => End::Failed(to_error(error)),
            // The function gave up its question. Its output is not the real one.
            Ok(_) if paused => End::Paused,
            Ok(output) => End::Done(output),
        });
    }

    /// Drops the function. Checkpoints that wait are still saved.
    fn finish(&mut self, end: End) {
        self.work = None;
        self.end = Some(end);
        self.run.close();
    }

    /// Saves one checkpoint after the other. True when one is done.
    fn poll_save(&mut self, context: &mut Context<'_>) -> bool {
        if self.saving.is_none() {
            let next = self.run.lock().saves.pop_front();
            let (Some(Save { checkpoint, done }), Some(storage)) = (next, &self.storage) else {
                return false;
            };
            let work = save(Arc::clone(storage), checkpoint, self.last.clone());
            self.saving = Some(Saving { work, done });
        }
        let Some(saving) = &mut self.saving else {
            return false;
        };
        let Poll::Ready(result) = saving.work.as_mut().poll(context) else {
            return false;
        };
        let result = result.map(|id| self.last = Some(id));
        if let Some(saving) = self.saving.take()
            && let Err(Err(error)) = saving.done.send(result)
        {
            warn!(
                "The checkpoint of a step cannot be saved, and the step is gone: {}",
                log_text(&error)
            );
        }
        true
    }

    /// Saves the last checkpoint of the run and says how it ended.
    pub(super) async fn end(self) -> (Result<()>, Option<End>) {
        let Some(storage) = self.storage else {
            return (Ok(()), self.end);
        };
        if matches!(self.end, Some(End::Failed(_))) {
            return (Ok(()), self.end);
        }
        let (name, signature) = (&self.run.name, &self.run.signature);
        let checkpoint = self.run.lock().replay.save(name, signature);
        let result = match checkpoint {
            Ok(checkpoint) => save(storage, checkpoint, self.last).await.map(drop),
            Err(error) => Err(error),
        };
        (result, self.end)
    }
}

fn save(
    storage: Arc<dyn CheckpointStorage>,
    mut checkpoint: WorkflowCheckpoint,
    last: Option<String>,
) -> BoxFuture<'static, Result<String>> {
    checkpoint.previous_checkpoint_id = last;
    Box::pin(async move {
        storage.save(&checkpoint).await?;
        info!("Created checkpoint {}", checkpoint.checkpoint_id);
        Ok(checkpoint.checkpoint_id)
    })
}

/// Wakes the driver, and remembers that the function can go on.
#[derive(Default)]
struct Relay {
    woken: AtomicBool,
    waker: Mutex<Option<Waker>>,
}

impl Relay {
    fn follow(&self, waker: &Waker) {
        self.woken.store(false, Ordering::Release);
        let mut own = self.waker.lock().unwrap_or_else(PoisonError::into_inner);
        *own = Some(waker.clone());
    }
}

impl Wake for Relay {
    fn wake(self: Arc<Self>) {
        self.woken.store(true, Ordering::Release);
        let waker = self.waker.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(waker) = &*waker {
            waker.wake_by_ref();
        }
    }
}
