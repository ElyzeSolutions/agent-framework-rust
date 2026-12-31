//! The layers around the clients for images, speech, files and live sessions.

mod files;
mod image;
mod names;
mod realtime;
mod speech;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::JsonMap;
use agent_framework_media::ServiceInfo;
use serde_json::Value;

use crate::operation::Start;

/// A client for images, speech, files or live sessions that tells about each request: a span, the time and the tokens.
///
/// With [`is_sensitive`](agent_framework_core::telemetry::Telemetry::is_sensitive) the spans also have the prompts, the images, the
/// words, the names of files and the open options. Sound that a model makes is never in a span: one answer has several MB.
///
/// The switches are the ones of the run in the values of the request, or else the ones of the process. A program puts it directly
/// around the client of the provider:
///
/// ```
/// use agent_framework_media::Layers;
/// use agent_framework_media::image::ImageGenerator;
/// use agent_framework_telemetry::ObservedMedia;
///
/// # fn build(generator: impl ImageGenerator + 'static) {
/// let generator = Layers::<dyn ImageGenerator>::new(generator)
///     .layer(|next| ObservedMedia::from_shared(next))
///     .build();
/// # }
/// ```
pub struct ObservedMedia<C: ?Sized>(Arc<C>);

impl<C: ?Sized> ObservedMedia<C> {
    /// Tells about this client. The answer is shared already, as a layer needs it.
    #[must_use]
    pub fn from_shared(client: Arc<C>) -> Arc<Self> {
        Arc::new(Self(client))
    }
}

impl<C: ?Sized> fmt::Debug for ObservedMedia<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ObservedMedia").finish_non_exhaustive()
    }
}

/// What is known before a request to a model.
fn start<'a>(info: &'a ServiceInfo, model: Option<&'a str>) -> Start<'a> {
    Start {
        operation: names::GENERATE_CONTENT,
        provider: info.provider.as_deref().unwrap_or_default(),
        model: model.or(info.default_model.as_deref()),
        address: info.url.as_deref(),
        ..Start::default()
    }
}

/// Open options as JSON text. Headers and a query can hold a credential, so they stay out also when private data is allowed.
fn open_options(options: &JsonMap) -> Option<String> {
    let mut shown = options.clone();
    shown.retain(|name, _| !matches!(name.as_str(), "extra_headers" | "extra_query"));
    (!shown.is_empty()).then(|| Value::Object(shown).to_string())
}
