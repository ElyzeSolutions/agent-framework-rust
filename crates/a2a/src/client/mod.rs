//! An agent on another machine.

mod agent;
mod builder;
mod connect;
mod forward;
mod hosts;
mod input_request;
mod items;
mod request;
mod run;
mod task;

pub use agent::A2AAgent;
pub use builder::{A2AAgentBuilder, Timeouts};
pub use forward::RequestMetadata;
pub use input_request::input_request_id;
