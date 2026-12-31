//! Puts layers around a client.

use std::sync::Arc;

type Layer<C> = Box<dyn FnOnce(Arc<C>) -> Arc<C> + Send>;

/// Puts layers around a client of one kind. The first layer that you add is the outermost one: it sees a request first.
///
/// ```
/// use agent_framework_media::Layers;
/// use agent_framework_media::image::ImageGenerator;
///
/// # fn build(generator: impl ImageGenerator + 'static) {
/// let generator = Layers::<dyn ImageGenerator>::new(generator)
///     .configure(|options| options.count = Some(1))
///     .logged()
///     .build();
/// # }
/// ```
#[must_use]
pub struct Layers<C: ?Sized> {
    client: Arc<C>,
    layers: Vec<Layer<C>>,
}

impl<C: ?Sized + 'static> Layers<C> {
    /// Starts with a client that others use too.
    pub fn around(client: Arc<C>) -> Self {
        Self {
            client,
            layers: Vec::new(),
        }
    }

    /// Adds a layer: a client of its own around the next one.
    pub fn layer(mut self, layer: impl FnOnce(Arc<C>) -> Arc<C> + Send + 'static) -> Self {
        self.layers.push(Box::new(layer));
        self
    }

    /// The client with all its layers.
    #[must_use]
    pub fn build(self) -> Arc<C> {
        let layers = self.layers.into_iter().rev();
        layers.fold(self.client, |next, layer| layer(next))
    }
}
