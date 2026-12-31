//! Layers around a model client of Agent Framework for Rust.
//!
//! - [`ChatLayers`]: puts layers around a client.
//! - [`CachedClient`]: the same request gets the same answer, without the model. A [`CacheScope`] says who may share an answer.
//! - [`RoutingClient`]: a [`Router`] chooses the client of each request, for example the [`SemanticRouter`].
//! - [`FailoverClient`]: another client takes over when one fails.
//! - [`ImageGeneratingClient`]: the image tool of a service works with every model.
//! - [`RealtimeToolClient`]: runs the tools that the model calls in a live session.
//! - [`ReducedClient`]: makes the messages of each request smaller.
//! - [`ToolSelectingClient`]: sends only the tools that fit the request.
//!
//! Each layer is a [`ChatClient`](agent_framework_core::ChatClient) of its own.

mod cache;
mod hash;
mod images;
mod layers;
mod realtime;
mod reduced;
mod routing;
mod same;
mod select;
mod similar;

pub use cache::{CacheScope, CachedClient, MemoryStore};
pub use images::{ImageGeneratingClient, ImageView};
pub use layers::{ChatClientBuilder, ChatLayers};
pub use realtime::RealtimeToolClient;
pub use reduced::ReducedClient;
pub use routing::{
    Attempt, FailoverClient, OrderedRouter, Router, RoutingClient, RoutingContext,
    ScoreAggregation, SemanticRouter, SemanticRouterBuilder, router_fn, shared_info,
};
pub use select::{NearestTools, ToolSelectingClient, ToolSelector};

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
