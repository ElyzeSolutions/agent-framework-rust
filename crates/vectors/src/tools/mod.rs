//! Tools with which a model uses a collection.
//!
//! - [`SearchTool`]: finds records near a question. It works with everything that has [`VectorSearch`](crate::VectorSearch).
//! - [`GetTool`], [`UpsertTool`], [`DeleteTool`]: work with records by key.
//!
//! Each tool can have a filter of the program. The model sees nothing of it and cannot remove it. It groups records; it is not a
//! permission. A program that must keep people apart also needs separate rights in the database.
//!
//! ```
//! use agent_framework_vectors::tools::{GetTool, SearchTool};
//! use agent_framework_vectors::{Collection, Filter, Param, ParamType};
//!
//! # fn run(notes: &Collection<serde_json::Map<String, serde_json::Value>>) -> agent_framework_types::Result<()> {
//! let topic = Param::new("topic", ParamType::one_of(["travel", "work"])).description("The topic to look in.");
//! let search = SearchTool::new(notes.clone())
//!     .filter(Filter::eq("tenant", "acme").and(Filter::eq("topic", topic)))
//!     .top(Param::new("count", ParamType::Integer).minimum(1).maximum(10).default_value(3))
//!     .build()?;
//! let get = GetTool::new(notes).filter(Filter::eq("tenant", "acme")).build()?;
//! # Ok(())
//! # }
//! ```

mod delete;
mod get;
mod page;
mod records;
mod search;
mod upsert;

use std::sync::Arc;

use agent_framework_core::{ArgumentError, IntoToolOutput, ToolError};
use agent_framework_types::{Content, Error};

pub use delete::DeleteTool;
pub use get::GetTool;
pub use page::PageValue;
pub use search::SearchTool;
pub use upsert::UpsertTool;

/// Turns one result into contents for the model.
type Mapper<R> = Arc<dyn Fn(R) -> Result<Vec<Content>, ToolError> + Send + Sync>;

fn mapper<R, O: IntoToolOutput>(map: impl Fn(R) -> O + Send + Sync + 'static) -> Mapper<R> {
    Arc::new(move |result| map(result).into_tool_output())
}

/// A mistake in one argument. The text of the error says what is wrong, and it holds no value of the model.
fn wrong_argument(name: &str, rule: &str, error: &Error) -> ToolError {
    ArgumentError::new(name, rule, error.message()).into()
}
