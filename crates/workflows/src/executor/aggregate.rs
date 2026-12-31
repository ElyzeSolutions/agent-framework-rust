//! An executor that joins messages to one value.

use std::sync::Arc;

use agent_framework_core::types::Result;

use crate::{Context, Executor, Memory, WorkflowData};

impl Executor {
    /// An executor that joins all messages to one value and sends the new value on after each message.
    ///
    /// `join` gets the value so far, which is `None` before the first message. When it gives `None`, the value is empty again and
    /// nothing is sent. The value stays for the next run of the workflow, and a checkpoint keeps it.
    ///
    /// ```
    /// use agent_framework_workflows::Executor;
    ///
    /// let sum = Executor::aggregate("sum", |sum: Option<i64>, number: i64| Some(sum.unwrap_or(0) + number));
    /// # sum.unwrap();
    /// ```
    ///
    /// # Errors
    ///
    /// The id is empty.
    pub fn aggregate<M, A>(
        id: impl Into<Arc<str>>,
        join: impl Fn(Option<A>, M) -> Option<A> + Send + Sync + 'static,
    ) -> Result<Self>
    where
        M: WorkflowData,
        A: WorkflowData,
    {
        let value: Memory<Option<A>> = Memory::new(None);
        let kept = value.clone();
        let handler = move |message: M, ctx: Context<A>| {
            let joined = join(value.get(), message);
            value.set(joined.clone());
            if let Some(joined) = joined {
                ctx.send(joined);
            }
            std::future::ready(Ok(()))
        };
        let build = Self::builder(id).kind("AggregatingExecutor").on(handler);
        build.keep("aggregate", &kept).build()
    }
}
