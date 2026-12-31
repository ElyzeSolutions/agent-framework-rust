//! What a caller can choose for an image.

use std::fmt;

use agent_framework_core::types::JsonMap;
use serde::{Deserialize, Serialize};

use crate::names::Names;

/// The options of a request for images. A value that is not set is up to the service.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageOptions {
    /// The model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// How many images.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    /// The size. A service without this size takes the nearest one or refuses the request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<ImageSize>,
    /// The file format, for example `image/png`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    /// How the service gives the images.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<ImageFormat>,
    /// Options of one service. They go into the request as they are.
    #[serde(skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// An open option can hold a header with a credential, so only the names are shown.
impl fmt::Debug for ImageOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            model,
            count,
            size,
            media_type,
            format,
            extra,
        } = self;
        f.debug_struct("ImageOptions")
            .field("model", model)
            .field("count", count)
            .field("size", size)
            .field("media_type", media_type)
            .field("format", format)
            .field("extra", &Names(extra))
            .finish()
    }
}

/// The size of an image in pixels. As a text it is `1024x768`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ImageSize {
    /// From left to right.
    pub width: u32,
    /// From top to bottom.
    pub height: u32,
}

impl ImageSize {
    /// A size.
    #[must_use]
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }
}

impl fmt::Display for ImageSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}

/// How the service gives an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ImageFormat {
    /// An address. It usually works only for a short time.
    Uri,
    /// The bytes.
    Data,
    /// The id of a file that stays at the service.
    Hosted,
}
