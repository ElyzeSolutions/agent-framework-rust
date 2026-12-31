//! Agents behind the chat window of OpenAI `ChatKit`.
//!
//! - [`types`]: the JSON of threads, their items and events.
//! - [`ThreadItemConverter`]: makes messages for an agent of the items of a thread.
//! - [`stream_agent_response`]: makes events for the browser of the answer of an agent.
//!
//! The program keeps the threads, serves the browser and knows who asks. A thread and an attachment have no owner in `ChatKit`, and
//! their ids come from the browser. So the program must read each of them together with the person who asks, and answer "not found"
//! for one of another person.
//!
//! ```
//! use agent_framework_chatkit::types::ThreadItem;
//! use agent_framework_chatkit::{ThreadItemConverter, stream_agent_response};
//! use agent_framework_core::types::Result;
//! use agent_framework_core::{Agent, RunRequest};
//! use futures_util::StreamExt as _;
//!
//! /// `items` are the last items of a thread that belongs to the person.
//! async fn answer(agent: &dyn Agent, thread_id: &str, items: &[ThreadItem]) -> Result<()> {
//!     let messages = ThreadItemConverter::new().to_agent_input(items).await?;
//!     let answer = agent.respond(RunRequest::new(messages));
//!     let mut events = std::pin::pin!(stream_agent_response(answer, thread_id, None));
//!     while let Some(event) = events.next().await {
//!         if let Some(event) = event?.for_browser() {
//!             println!("data: {}\n", serde_json::to_string(&event)?);
//!         }
//!     }
//!     Ok(())
//! }
//! ```

mod converter;
mod hooks;
mod stream;
pub mod types;

pub use converter::{ThreadItemConverter, simple_to_agent_input};
pub use hooks::ConvertThreadItems;
pub use stream::{NewId, stream_agent_response};

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
