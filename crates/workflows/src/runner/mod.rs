//! The rounds of a workflow.

mod context;
mod edge;
mod engine;
mod join;
mod restore;
mod rounds;

use agent_framework_core::types::Result;
use futures_util::TryStreamExt as _;
use futures_util::stream::FuturesUnordered;

pub use context::RunnerContext;
pub use edge::{DeliveryStatus, EdgeRunner, Route};
pub(crate) use engine::{Engine, Progress};
pub(crate) use restore::restore_error;
pub(crate) use rounds::show_while;

/// Does all works at the same time. The first error drops the rest where it waits, also when the works before it never end.
async fn all(works: impl IntoIterator<Item = impl Future<Output = Result<()>>>) -> Result<()> {
    let works: FuturesUnordered<_> = works.into_iter().collect();
    works.try_collect().await
}
