//! Puts layers around a client for closed questions.

use std::sync::Arc;

use agent_framework_core::decision::{
    DecisionClient, DecisionClientInfo, DecisionOptions, DecisionRequest, DecisionResponse,
};
use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, share};

type Shared = Arc<dyn DecisionClient>;
type Layer = Box<dyn FnOnce(Shared) -> Shared + Send>;

/// Puts layers around a client for closed questions. The first layer that you add is the outermost one: it sees a request first.
#[must_use]
pub struct DecisionClientBuilder {
    client: Shared,
    layers: Vec<Layer>,
}

impl DecisionClientBuilder {
    /// Starts with the client that does the work.
    pub fn new(client: impl DecisionClient + 'static) -> Self {
        Self {
            client: share(client, |it| it),
            layers: Vec::new(),
        }
    }

    /// Adds an own client around the next one.
    pub fn wrap<T: DecisionClient + 'static>(
        mut self,
        layer: impl FnOnce(Arc<dyn DecisionClient>) -> T + Send + 'static,
    ) -> Self {
        let layer = |next| {
            let client: Shared = share(layer(next), |it| it);
            client
        };
        self.layers.push(Box::new(layer));
        self
    }

    /// Changes the options of each request. The function gets a copy: the options of the caller stay as they are.
    pub fn configure(self, change: impl Fn(&mut DecisionOptions) + Send + Sync + 'static) -> Self {
        self.wrap(move |next| WithOptions { next, change })
    }

    /// The client with all its layers.
    #[must_use]
    pub fn build(self) -> Arc<dyn DecisionClient> {
        let layers = self.layers.into_iter().rev();
        layers.fold(self.client, |next, layer| layer(next))
    }
}

/// A short way to start a list of layers.
///
/// ```
/// use agent_framework_clients::DecisionLayers;
/// # fn build(client: impl agent_framework_core::decision::DecisionClient + 'static) {
/// let client = client
///     .layers()
///     .configure(|options| {
///         options.model.get_or_insert("my-model".to_owned());
///     })
///     .build();
/// # }
/// ```
pub trait DecisionLayers: DecisionClient + Sized + 'static {
    /// Starts a list of layers around this client.
    fn layers(self) -> DecisionClientBuilder {
        DecisionClientBuilder::new(self)
    }
}

impl<T: DecisionClient + 'static> DecisionLayers for T {}

struct WithOptions<F> {
    next: Shared,
    change: F,
}

impl<F: Fn(&mut DecisionOptions) + Send + Sync> DecisionClient for WithOptions<F> {
    fn decide<'a>(
        &'a self,
        request: &'a DecisionRequest,
        options: &'a DecisionOptions,
    ) -> BoxFuture<'a, Result<DecisionResponse>> {
        Box::pin(async move {
            let mut options = options.clone();
            (self.change)(&mut options);
            self.next.decide(request, &options).await
        })
    }

    fn info(&self) -> DecisionClientInfo {
        self.next.info()
    }
}
