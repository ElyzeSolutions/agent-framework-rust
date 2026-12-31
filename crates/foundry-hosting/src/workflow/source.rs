//! Where a host gets a workflow for a request.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use agent_framework_workflows::Workflow;

type Make<R> = dyn Fn(Arc<R>) -> BoxFuture<'static, Result<Workflow>> + Send + Sync;

/// A function that builds a new workflow for each request `R`.
///
/// An executor keeps values between its runs, so two requests never share one. The function must build all executors again. It can use
/// one agent for all workflows, but not one that remembers something itself, for example another workflow. The function must not
/// start any work.
pub struct WorkflowSource<R> {
    make: Arc<Make<R>>,
    id: Option<Arc<str>>,
}

impl<R> Clone for WorkflowSource<R> {
    fn clone(&self) -> Self {
        let (make, id) = (Arc::clone(&self.make), self.id.clone());
        Self { make, id }
    }
}

impl<R> fmt::Debug for WorkflowSource<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WorkflowSource")
    }
}

impl<R: Send + Sync + 'static> WorkflowSource<R> {
    /// Builds a workflow with this function. An [`InvalidHostedRequest`](crate::InvalidHostedRequest) of it goes to the caller, each
    /// other error only into the log.
    pub fn new<F>(make: impl Fn(Arc<R>) -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = Result<Workflow>> + Send + 'static,
    {
        let make: Arc<Make<R>> = Arc::new(move |request| Box::pin(make(request)));
        Self { make, id: None }
    }

    /// Names the workflow. A server with several protocols needs it, because it cannot see which workflow a function builds. Give all
    /// protocols the same id, and only when they serve the same workflow.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// The id that [`with_id`](Self::with_id) gave.
    #[must_use]
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// A new workflow for this request.
    ///
    /// # Errors
    ///
    /// The function failed, or its workflow is not new: it did run, it has a storage of its own, or another request has one of its
    /// executors, or an agent of it that remembers something itself.
    pub async fn resolve(&self, request: &Arc<R>) -> Result<Workflow> {
        let workflow = (self.make)(Arc::clone(request)).await?;
        workflow.reserve()?;
        Ok(workflow)
    }
}
