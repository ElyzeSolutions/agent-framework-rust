//! The client of [TypeSafe AI](https://typesafe.ai) for Agent Framework for Rust.
//!
//! A System One model such as Jev writes no free text. It answers [`Questions`] with a number, a label or a score, and the answer is a
//! [`SystemOneResponse`]. It can also choose a tool, when each argument of the tool has a fixed list of values.
//!
//! ```no_run
//! use agent_framework_core::types::Message;
//! use agent_framework_core::{ChatClient, ChatOptions, ChatRequest, Delivery};
//! use agent_framework_typesafe::{Question, Questions, SystemOneResponse, TypeSafeChatClient};
//!
//! # async fn run() -> Result<(), agent_framework_core::types::Error> {
//! // The key comes from `TYPESAFE_API_KEY`.
//! let client = TypeSafeChatClient::from_environment()?;
//! let options = ChatOptions {
//!     response_format: Some(Questions::new().with("urgent", Question::noul("Is this urgent?")).into()),
//!     ..ChatOptions::default()
//! };
//! let request = ChatRequest::new(vec![Message::user("The server is down!")], options);
//! let answer = client.respond(request.with_delivery(Delivery::Whole)).finish().await?;
//! let answers = answer.raw.get::<SystemOneResponse>();
//! println!("{:?}", answers.and_then(|answers| answers.noul("urgent")));
//! # Ok(())
//! # }
//! ```

mod answer;
mod client;
mod errors;
pub mod plan;
mod question;
mod state;

pub use agent_framework_transport::ServiceError;
pub use answer::{Answer, BoxCoordinates, SystemOneResponse, Usage};
pub use client::{TypeSafeChatClient, TypeSafeChatClientBuilder};
pub use question::{Question, Questions};
pub use state::state;

/// The address of the service.
pub const TYPESAFE_URL: &str = "https://api.typesafe.ai";
/// The model for a request and a client that name none.
pub const USUAL_MODEL: &str = "jev-latest";

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
