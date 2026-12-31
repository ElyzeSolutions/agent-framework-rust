//! The bytes of a file with its name.

use std::fmt;
use std::path::{Path, PathBuf};

use agent_framework_core::types::{Content, Error, ErrorKind, Result, detect_media_type};
use bytes::Bytes;

use crate::files::FileDownload;
use crate::media_type_of;

/// A file in memory. A clone shares the bytes.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct FileData {
    /// The bytes.
    pub bytes: Bytes,
    /// The media type, for example `audio/wav`.
    pub media_type: Option<String>,
    /// The name of the file, without a folder.
    pub name: Option<String>,
}

impl FileData {
    /// Bytes without a name. The media type comes from the first bytes, when they have a known mark.
    pub fn new(bytes: impl Into<Bytes>) -> Self {
        let bytes = bytes.into();
        Self {
            media_type: detect_media_type(&bytes).map(str::to_owned),
            bytes,
            name: None,
        }
    }

    /// Gives the file a name. The ending of the name also says the media type, when it is a known one.
    #[must_use]
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        let name = name.into();
        if let Some(media_type) = media_type_of(&name) {
            self.media_type = Some(media_type.to_owned());
        }
        self.name = Some(name);
        self
    }

    /// Sets the media type.
    #[must_use]
    pub fn with_media_type(mut self, media_type: impl Into<String>) -> Self {
        self.media_type = Some(media_type.into());
        self
    }

    /// Reads a file of this computer. Its name goes with it, but not its folder.
    ///
    /// # Errors
    ///
    /// The file cannot be read.
    pub async fn read(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let bytes = tokio::fs::read(path).await.map_err(Error::other)?;
        let data = Self::new(bytes);
        Ok(match path.file_name() {
            Some(name) => data.with_name(name.to_string_lossy()),
            None => data,
        })
    }

    /// Writes the file to this computer and gives its path. In a folder, or with an empty path, the file gets its own name, or a random one
    /// with the ending of its media type. The name never leads out of the folder. A caller who drops this future leaves no file behind.
    ///
    /// # Errors
    ///
    /// There is a file at this place already, or it cannot be written.
    pub async fn save(self, path: impl AsRef<Path>) -> Result<PathBuf> {
        let random = uuid::Uuid::new_v4().simple().to_string();
        FileDownload::from_data(self)
            .save(&random, path.as_ref())
            .await
    }

    /// The bytes of a `data` part of a message.
    ///
    /// # Errors
    ///
    /// The part has no bytes inside, for example because it is an address.
    pub fn from_content(content: &Content) -> Result<Self> {
        let bytes = content.bytes()?.ok_or_else(|| {
            let text = format!(
                "Expected the bytes of a file, not '{}'.",
                content.type_name()
            );
            Error::new(ErrorKind::InvalidValue, text)
        })?;
        Ok(Self {
            bytes: bytes.into(),
            media_type: content.media_type().map(str::to_owned),
            name: content.as_media().and_then(|media| media.name.clone()),
        })
    }

    /// The file as a part of a message.
    #[must_use]
    pub fn to_content(&self) -> Content {
        let media_type = self.media_type.as_deref();
        let media_type = media_type.unwrap_or("application/octet-stream");
        let mut content = Content::data(&self.bytes, media_type);
        if let Some(media) = content.as_media_mut() {
            media.name.clone_from(&self.name);
        }
        content
    }
}

impl fmt::Debug for FileData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileData")
            .field("bytes", &self.bytes.len())
            .field("media_type", &self.media_type)
            .field("name", &self.name)
            .finish()
    }
}
