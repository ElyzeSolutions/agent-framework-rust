//! Puts layers around a model client.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{
    BoxFuture, CacheStore, ChatClient, ChatOptions, ChatRequest, ChatStream, ClientInfo, Compaction,
};

use agent_framework_media::image::ImageGenerator;

use crate::{
    CacheScope, CachedClient, ImageGeneratingClient, ReducedClient, ToolSelectingClient,
    ToolSelector,
};

type Shared = Arc<dyn ChatClient>;
type Layer = Box<dyn FnOnce(Shared) -> Shared + Send>;

/// Puts layers around a model client. The first layer that you add is the outermost one: it sees a request first.
///
/// A layer is a client of its own, so it works with an agent and without one. In a run it is inside of all middleware, and it sees
/// each request in its last form.
#[must_use]
pub struct ChatClientBuilder {
    client: Shared,
    layers: Vec<Layer>,
}

impl ChatClientBuilder {
    /// Starts with the client that does the work.
    pub fn new(client: impl ChatClient + 'static) -> Self {
        Self {
            client: Arc::new(client),
            layers: Vec::new(),
        }
    }

    /// Adds an own client around the next one.
    pub fn wrap<T: ChatClient + 'static>(
        mut self,
        layer: impl FnOnce(Arc<dyn ChatClient>) -> T + Send + 'static,
    ) -> Self {
        self.layers.push(Box::new(|next| Arc::new(layer(next))));
        self
    }

    /// Adds a function around each request. It gets the request and the next client.
    pub fn wrap_fn(
        self,
        call: impl Fn(ChatRequest, &dyn ChatClient) -> ChatStream + Send + Sync + 'static,
    ) -> Self {
        self.wrap(move |next| WithFunction { next, call })
    }

    /// Changes the options of each request. The function gets a copy: the options of the caller stay as they are.
    pub fn configure(self, change: impl Fn(&mut ChatOptions) + Send + Sync + 'static) -> Self {
        self.wrap_fn(move |mut request, next| {
            change(&mut request.options);
            next.respond(request)
        })
    }

    /// Keeps the answers. See [`CachedClient`], also for more settings with [`wrap`](Self::wrap).
    pub fn cached(self, store: impl CacheStore + 'static, scope: CacheScope) -> Self {
        self.wrap(move |next| CachedClient::new(next, store, scope))
    }

    /// Makes the messages of each request smaller. See [`ReducedClient`].
    pub fn reduced(self, compaction: Compaction) -> Self {
        self.wrap(move |next| ReducedClient::new(next, compaction))
    }

    /// Sends only the tools that fit the request. See [`ToolSelectingClient`].
    pub fn select_tools(self, selector: impl ToolSelector + 'static) -> Self {
        self.wrap(move |next| ToolSelectingClient::new(next, selector))
    }

    /// Makes the images that the model asks for. See [`ImageGeneratingClient`], also for more settings with [`wrap`](Self::wrap).
    pub fn images(self, images: impl ImageGenerator + 'static) -> Self {
        self.wrap(move |next| ImageGeneratingClient::new(next, images))
    }

    /// The client with all its layers.
    #[must_use]
    pub fn build(self) -> Arc<dyn ChatClient> {
        let layers = self.layers.into_iter().rev();
        layers.fold(self.client, |next, layer| layer(next))
    }
}

/// A short way to start a list of layers.
///
/// ```
/// use agent_framework_clients::{CacheScope, ChatLayers, MemoryStore};
/// # fn build(client: impl agent_framework_core::ChatClient + 'static) {
/// let client = client
///     .layers()
///     .configure(|options| options.temperature = Some(0.0))
///     .cached(MemoryStore::new(10_000_000), CacheScope::everyone())
///     .build();
/// # }
/// ```
pub trait ChatLayers: ChatClient + Sized + 'static {
    /// Starts a list of layers around this client.
    fn layers(self) -> ChatClientBuilder {
        ChatClientBuilder::new(self)
    }
}

impl<T: ChatClient + 'static> ChatLayers for T {}

struct WithFunction<F> {
    next: Shared,
    call: F,
}

impl<F> ChatClient for WithFunction<F>
where
    F: Fn(ChatRequest, &dyn ChatClient) -> ChatStream + Send + Sync,
{
    fn info(&self) -> &ClientInfo {
        self.next.info()
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        (self.call)(request, self.next.as_ref())
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        self.next.close()
    }
}
