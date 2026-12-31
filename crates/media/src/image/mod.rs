//! Images: make new ones, and change images that are there.

mod layers;
mod options;

use std::sync::Arc;

use agent_framework_core::types::{Content, Raw, Result, UsageDetails};
use agent_framework_core::{BoxFuture, ModelCallInfo};
use serde::{Deserialize, Serialize};

pub use options::{ImageFormat, ImageOptions, ImageSize};

use crate::{FileData, ServiceInfo};

/// One request for images.
#[derive(Debug, Clone, Default)]
pub struct ImageRequest {
    /// What the images show, or how the original images change.
    pub prompt: String,
    /// The images to change. Without them, the service makes new images.
    pub originals: Vec<Content>,
    /// The options.
    pub options: ImageOptions,
    /// The run that this request belongs to, with its values, for example headers.
    pub call: ModelCallInfo,
}

impl ImageRequest {
    /// Asks for new images.
    pub fn new(prompt: impl Into<String>) -> Self {
        Self {
            prompt: prompt.into(),
            ..Self::default()
        }
    }

    /// Adds an image that the service changes.
    #[must_use]
    pub fn with_original(mut self, image: Content) -> Self {
        self.originals.push(image);
        self
    }

    /// Adds the bytes of an image that the service changes. Without a media type they count as PNG.
    #[must_use]
    pub fn with_original_file(self, mut image: FileData) -> Self {
        image.media_type.get_or_insert_with(|| "image/png".into());
        self.with_original(image.to_content())
    }

    /// Sets the options.
    #[must_use]
    pub fn with_options(mut self, options: ImageOptions) -> Self {
        self.options = options;
        self
    }
}

/// The images of one request.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImageResponse {
    /// The images: `data`, `uri` or `hosted_file` parts.
    #[serde(default)]
    pub contents: Vec<Content>,
    /// The token counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_details: Option<UsageDetails>,
    /// What the provider gave. It is not in JSON.
    #[serde(skip)]
    pub raw: Raw,
}

/// Makes and changes images.
pub trait ImageGenerator: Send + Sync {
    /// The service behind this generator.
    fn info(&self) -> &ServiceInfo;

    /// Makes images. Nothing is sent before the first poll, and a dropped future stops the request.
    fn generate(&self, request: ImageRequest) -> BoxFuture<'_, Result<ImageResponse>>;
}

#[deny(clippy::missing_trait_methods)]
impl<T: ImageGenerator + ?Sized> ImageGenerator for Arc<T> {
    fn info(&self) -> &ServiceInfo {
        (**self).info()
    }

    fn generate(&self, request: ImageRequest) -> BoxFuture<'_, Result<ImageResponse>> {
        (**self).generate(request)
    }
}
