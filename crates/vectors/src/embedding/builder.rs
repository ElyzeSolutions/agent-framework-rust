//! Layers around an embedding client.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::telemetry::Telemetry;
use agent_framework_telemetry::{LoggedEmbeddingClient, ObservedEmbeddingClient};
use agent_framework_types::{Content, Result};
use serde_json::Value;

use super::cache::Cached;
use super::{EmbeddingCache, EmbeddingClient, EmbeddingClientInfo, EmbeddingOptions, Embeddings};

type Inner = Arc<dyn EmbeddingClient>;
type Layer = Box<dyn FnOnce(Inner) -> Inner + Send>;

/// Puts layers around an embedding client. The first layer that you add is the outermost one: it sees a request first.
pub struct EmbeddingClientBuilder {
    client: Inner,
    layers: Vec<Layer>,
}

impl EmbeddingClientBuilder {
    /// Starts with the client that does the work.
    pub fn new(client: impl EmbeddingClient + 'static) -> Self {
        Self {
            client: Arc::new(client),
            layers: Vec::new(),
        }
    }

    /// Adds an own client around the next one.
    #[must_use]
    pub fn wrap<T: EmbeddingClient + 'static>(
        mut self,
        layer: impl FnOnce(Arc<dyn EmbeddingClient>) -> T + Send + 'static,
    ) -> Self {
        self.layers.push(Box::new(|next| Arc::new(layer(next))));
        self
    }

    /// Adds a function around the call. It gets the inputs, the options and the next client.
    #[must_use]
    pub fn wrap_fn<F>(self, call: F) -> Self
    where
        F: for<'a> Fn(
                &'a [Content],
                &'a EmbeddingOptions,
                &'a dyn EmbeddingClient,
            ) -> BoxFuture<'a, Result<Embeddings>>
            + Send
            + Sync
            + 'static,
    {
        self.wrap(move |next| WithFunction { next, call })
    }

    /// Changes the options of each request. The function gets a copy: the options of the caller stay as they are.
    #[must_use]
    pub fn configure(self, change: impl Fn(&mut EmbeddingOptions) + Send + Sync + 'static) -> Self {
        self.wrap(move |next| Configured { next, change })
    }

    /// Keeps the embeddings. An input that is in the cache does not go to the client.
    #[must_use]
    pub fn cached(self, cache: impl EmbeddingCache + 'static) -> Self {
        self.cached_with(cache, Vec::new())
    }

    /// The same, with more values in the key: two clients with different values do not share their embeddings.
    #[must_use]
    pub fn cached_with(self, cache: impl EmbeddingCache + 'static, key_values: Vec<Value>) -> Self {
        self.wrap(move |next| Cached::new(next, cache, key_values))
    }

    /// Writes a log line when a request starts and when it ends, see [`LoggedEmbeddingClient`].
    #[must_use]
    pub fn logged(self) -> Self {
        self.wrap(LoggedEmbeddingClient::from_shared)
    }

    /// The same with these switches and not the ones of the process.
    #[must_use]
    pub fn logged_with(self, telemetry: Telemetry) -> Self {
        self.wrap(|next| LoggedEmbeddingClient::from_shared(next).with_telemetry(telemetry))
    }

    /// Makes a span for each request and measures it, see [`ObservedEmbeddingClient`].
    #[must_use]
    pub fn traced(self) -> Self {
        self.wrap(ObservedEmbeddingClient::from_shared)
    }

    /// The same with these switches and not the ones of the process.
    #[must_use]
    pub fn traced_with(self, telemetry: Telemetry) -> Self {
        self.wrap(|next| ObservedEmbeddingClient::from_shared(next).with_telemetry(telemetry))
    }

    /// The client with all its layers.
    #[must_use]
    pub fn build(self) -> Arc<dyn EmbeddingClient> {
        let layers = self.layers.into_iter().rev();
        layers.fold(self.client, |next, layer| layer(next))
    }
}

/// A short way to start a list of layers.
pub trait EmbeddingLayers: EmbeddingClient + Sized + 'static {
    /// Starts a list of layers around this client.
    fn layers(self) -> EmbeddingClientBuilder {
        EmbeddingClientBuilder::new(self)
    }
}

impl<T: EmbeddingClient + 'static> EmbeddingLayers for T {}

struct WithFunction<F> {
    next: Inner,
    call: F,
}

impl<F> EmbeddingClient for WithFunction<F>
where
    F: for<'a> Fn(
            &'a [Content],
            &'a EmbeddingOptions,
            &'a dyn EmbeddingClient,
        ) -> BoxFuture<'a, Result<Embeddings>>
        + Send
        + Sync,
{
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        (self.call)(inputs, options, &self.next)
    }

    fn info(&self) -> EmbeddingClientInfo {
        self.next.info()
    }
}

struct Configured<F> {
    next: Inner,
    change: F,
}

impl<F: Fn(&mut EmbeddingOptions) + Send + Sync> EmbeddingClient for Configured<F> {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        let mut options = options.clone();
        (self.change)(&mut options);
        Box::pin(async move { self.next.embed(inputs, &options).await })
    }

    fn info(&self) -> EmbeddingClientInfo {
        self.next.info()
    }
}
