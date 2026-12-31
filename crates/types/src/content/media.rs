//! Files, and what a caller can ask about them.

use std::fmt;

use base64::Engine as _;
use serde::Serialize;

use super::{Content, ContentKind};
use crate::media_type::BASE64;
use crate::{DataUri, Error, ErrorKind, Result, ShownUri};

/// A file inside the message or on a server.
#[derive(Clone, Default, PartialEq, Eq, Serialize)]
pub struct MediaContent {
    /// `data:image/png;base64,...` for the bytes themselves, or the address of the file.
    pub uri: String,
    /// The media type, for example `image/png`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    /// The name of the file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The id of the file at the provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_id: Option<String>,
}

impl fmt::Debug for MediaContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            uri,
            media_type,
            name,
            file_id,
        } = self;
        f.debug_struct("MediaContent")
            .field("uri", &ShownUri(uri))
            .field("media_type", media_type)
            .field("name", name)
            .field("file_id", file_id)
            .finish()
    }
}

/// A file at the provider.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct HostedFile {
    /// The id of the file.
    pub file_id: String,
    /// The media type.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    /// The name of the file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// A store for search at the provider.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct HostedVectorStore {
    /// The id of the store.
    pub vector_store_id: String,
}

impl Content {
    /// The file of a `data` or `uri` part.
    #[must_use]
    pub fn as_media(&self) -> Option<&MediaContent> {
        match &self.kind {
            ContentKind::Data(media) | ContentKind::Uri(media) => Some(media),
            _ => None,
        }
    }

    /// The file of a `data` or `uri` part, to change it.
    pub fn as_media_mut(&mut self) -> Option<&mut MediaContent> {
        match &mut self.kind {
            ContentKind::Data(media) | ContentKind::Uri(media) => Some(media),
            _ => None,
        }
    }

    /// The media type of a file: of its data, of its address or at the provider.
    #[must_use]
    pub fn media_type(&self) -> Option<&str> {
        match &self.kind {
            ContentKind::Data(media) | ContentKind::Uri(media) => media.media_type.as_deref(),
            ContentKind::HostedFile(file) => file.media_type.as_deref(),
            _ => None,
        }
    }

    /// True when the media type starts with this name, for example `image` for `image/png`. Capital letters do not matter.
    ///
    /// # Errors
    ///
    /// This part has no media type.
    pub fn has_top_level_media_type(&self, name: &str) -> Result<bool> {
        let media_type = self
            .media_type()
            .ok_or_else(|| Error::new(ErrorKind::Content, "no media_type found"))?;
        let top = media_type
            .split_once('/')
            .map_or(media_type, |(top, _)| top);
        Ok(top.trim().eq_ignore_ascii_case(name))
    }

    /// The data of a file as base64. There is none when the file is not inside the message.
    ///
    /// # Errors
    ///
    /// The `data:` address has a mistake, or its data is not base64.
    pub fn base64_data(&self) -> Result<Option<&str>> {
        let Some(media) = self
            .as_media()
            .filter(|media| media.uri.starts_with("data:"))
        else {
            return Ok(None);
        };
        let parts = DataUri::parse(&media.uri)?;
        if parts.is_base64 {
            Ok(Some(parts.payload))
        } else {
            let message = "Data URI must use base64 encoding";
            Err(Error::new(ErrorKind::Content, message))
        }
    }

    /// The bytes of a file. There are none when the file is not inside the message.
    ///
    /// # Errors
    ///
    /// The `data:` address has a mistake, or its data is not valid base64. White space in the data is no mistake.
    pub fn bytes(&self) -> Result<Option<Vec<u8>>> {
        let Some(data) = self.base64_data()? else {
            return Ok(None);
        };
        let decoded = if data.contains(|letter: char| letter.is_ascii_whitespace()) {
            BASE64.decode(data.split_ascii_whitespace().collect::<String>())
        } else {
            BASE64.decode(data)
        };
        decoded.map(Some).map_err(|error| {
            let message = format!("Failed to decode base64 data: {error}");
            Error::new(ErrorKind::Content, message).with_source(error)
        })
    }
}
