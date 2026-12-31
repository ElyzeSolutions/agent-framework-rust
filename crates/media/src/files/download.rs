//! A file on its way from the provider.

use std::fmt;

use agent_framework_core::types::{Content, Error, ErrorKind, Result};
use bytes::{Bytes, BytesMut};
use futures_util::stream::{self, BoxStream, StreamExt, TryStreamExt};

use crate::FileData;

/// A file whose bytes still arrive. Drop it to stop the request.
#[non_exhaustive]
pub struct FileDownload {
    /// The media type.
    pub media_type: Option<String>,
    /// The name that the provider gives. It can hold folders: do not use it as a path. [`download_to`](super::FileClientExt::download_to)
    /// makes a safe name of it.
    pub name: Option<String>,
    /// The bytes in the order in which they arrive.
    pub body: BoxStream<'static, Result<Bytes>>,
}

impl FileDownload {
    /// A file whose bytes still arrive.
    #[must_use]
    pub fn new(
        media_type: Option<String>,
        name: Option<String>,
        body: BoxStream<'static, Result<Bytes>>,
    ) -> Self {
        Self {
            media_type,
            name,
            body,
        }
    }

    /// A file that is complete already.
    #[must_use]
    pub fn from_data(file: FileData) -> Self {
        Self {
            media_type: file.media_type,
            name: file.name,
            body: stream::iter([Ok(file.bytes)]).boxed(),
        }
    }

    /// Reads the whole file into memory. It stops with an error when the file is longer than `limit` bytes.
    ///
    /// # Errors
    ///
    /// The file is too long, or the connection breaks.
    pub async fn read(mut self, limit: usize) -> Result<FileData> {
        let mut all = BytesMut::new();
        while let Some(part) = self.body.try_next().await? {
            if all.len().saturating_add(part.len()) > limit {
                let text = format!("The file is longer than {limit} bytes.");
                return Err(Error::new(ErrorKind::InvalidValue, text));
            }
            all.extend_from_slice(&part);
        }
        Ok(FileData {
            bytes: all.freeze(),
            media_type: self.media_type,
            name: self.name,
        })
    }

    /// Reads the whole file as a part of a message. A file without a media type is `application/octet-stream`.
    ///
    /// # Errors
    ///
    /// The same ones as for [`read`](Self::read).
    pub async fn to_content(self, limit: usize) -> Result<Content> {
        Ok(self.read(limit).await?.to_content())
    }
}

impl fmt::Debug for FileDownload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileDownload")
            .field("media_type", &self.media_type)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}
