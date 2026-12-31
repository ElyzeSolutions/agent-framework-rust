//! Futures inside of the handlers of the SDK. A handler runs on a thread for blocking work and waits there for its future.

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{BoxFuture, StopToken};
use durabletask::activity_context::ActivityContext;
use durabletask::entity_dispatch::EntityContext;
use durabletask::task_registry::{Activity, Entity, Orchestration, Orchestrator};
use futures_util::FutureExt;
use serde_json::Value;
use tokio::runtime::Handle;

use crate::worker::{
    ActivityCall, ActivityHandler, EntityCall, EntityHandler, EntityReply, Fault, Signals,
    StateWrite,
};

/// What the handlers of one delivery need from the worker.
#[derive(Clone)]
pub(crate) struct Delivery {
    runtime: Handle,
    signals: Signals,
    /// A handler asked for a new delivery.
    is_given_back: Arc<AtomicBool>,
    /// An operation changed the state of the entity. The scheduler saves it after the last one.
    has_new_state: Arc<AtomicBool>,
}

impl Delivery {
    pub(crate) fn new(signals: Signals, runtime: Handle) -> Self {
        Self {
            runtime,
            signals,
            is_given_back: Arc::default(),
            has_new_state: Arc::default(),
        }
    }

    pub(crate) fn is_given_back(&self) -> bool {
        self.is_given_back.load(Ordering::Acquire)
    }
}

/// A mark of the delivery on this thread.
fn mark(of: impl FnOnce(&Delivery) -> &Arc<AtomicBool>) -> Option<Arc<AtomicBool>> {
    DELIVERY.with_borrow(|delivery| delivery.as_ref().map(|delivery| Arc::clone(of(delivery))))
}

thread_local! {
    /// The SDK has no place for it in its calls.
    static DELIVERY: RefCell<Option<Delivery>> = const { RefCell::new(None) };
}

/// Runs the code of a delivery on this thread.
pub(crate) fn with_delivery<T>(delivery: Delivery, run: impl FnOnce() -> T) -> T {
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            DELIVERY.set(None);
        }
    }
    DELIVERY.set(Some(delivery));
    let _clear = Clear;
    run()
}

/// Waits for the future of a handler. A worker that is gone drops it.
fn wait<T>(
    start: impl FnOnce(StopToken) -> BoxFuture<'static, Result<T, Fault>>,
) -> anyhow::Result<T> {
    let delivery = DELIVERY.with_borrow(Clone::clone);
    let delivery = delivery.ok_or_else(|| anyhow::anyhow!("a handler ran outside of a worker"))?;
    let given_back = || anyhow::anyhow!("the worker gives the step back");
    // The whole delivery goes back, so a later operation of it must not start.
    if delivery.is_given_back() {
        return Err(given_back());
    }
    let killed = delivery.signals.killed.clone();
    let future = start(delivery.signals.ending.clone());
    let result = delivery.runtime.block_on(async move {
        tokio::select! {
            biased;
            _ = killed.stopped() => Err(Fault::Redeliver),
            result = AssertUnwindSafe(future).catch_unwind() => result.unwrap_or_else(|_| Err(panicked())),
        }
    });
    result.map_err(|fault| match fault {
        Fault::Failed(error) => anyhow::Error::new(error),
        Fault::Redeliver => {
            delivery.is_given_back.store(true, Ordering::Release);
            given_back()
        }
    })
}

fn panicked() -> Fault {
    Fault::Failed(Error::new(
        ErrorKind::Other,
        "The code of the step panicked.",
    ))
}

/// The handler of an entity.
pub(crate) fn entity(handler: Arc<dyn EntityHandler>) -> Box<Entity> {
    Box::new(move |context: &mut EntityContext<'_>| {
        let handler = Arc::clone(&handler);
        let entity = context.id().clone();
        let operation = context.operation().to_owned();
        let input = context.optional_input()?;
        let state = context.raw_state().map(str::to_owned);
        let is_signal = context.is_signal();
        let has_new_state = mark(|delivery| &delivery.has_new_state);
        let is_new = |mark: &Arc<AtomicBool>| mark.load(Ordering::Acquire);
        let is_saved = !has_new_state.as_ref().is_some_and(is_new);
        let reply = wait(move |ending| {
            let call = EntityCall {
                entity,
                operation,
                input,
                state,
                is_saved,
                is_signal,
                ending,
            };
            Box::pin(async move { handler.call(call).await })
        })?;
        if let Some(mark) = has_new_state.filter(|_| reply.state != StateWrite::Keep) {
            mark.store(true, Ordering::Release);
        }
        commit(context, reply)
    })
}

fn commit(context: &mut EntityContext<'_>, reply: EntityReply) -> anyhow::Result<Option<Value>> {
    for signal in reply.signals {
        let time = signal.at.map(Into::into);
        context.signal(&signal.entity, &signal.operation, signal.input, time)?;
    }
    match reply.state {
        StateWrite::Keep => {}
        StateWrite::Replace(state) => context.set_raw_state(state),
        StateWrite::Delete => context.delete_state(),
    }
    Ok(reply.result)
}

/// The handler of a step.
pub(crate) fn activity(handler: Arc<dyn ActivityHandler>) -> Box<Activity> {
    Box::new(move |context: &ActivityContext<'_>, input| {
        let handler = Arc::clone(&handler);
        let step = context.activity;
        let (instance, name) = (step.instance_id.to_owned(), step.name.to_owned());
        let number = step.task_id;
        wait(move |ending| {
            let call = ActivityCall {
                instance,
                name,
                number,
                input,
                ending,
            };
            Box::pin(async move { handler.call(call).await })
        })
    })
}

/// The code of an orchestration. It is no future, and a panic in it is a failure of the instance and not of the worker.
pub(crate) fn orchestration(
    code: impl Fn(&mut Orchestration<'_, '_>, Value) -> anyhow::Result<Value> + Send + Sync + 'static,
) -> Box<Orchestrator> {
    Box::new(move |context, input| {
        let result = catch_unwind(AssertUnwindSafe(|| code(context, input)));
        result.unwrap_or_else(|_| anyhow::bail!("The code of the orchestration panicked."))
    })
}
