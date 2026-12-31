//! The converter with the defaults.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Content, Message, Result};
use bytes::Bytes;

use crate::hooks::{ConvertThreadItems, plain_type, preview};
use crate::types::{Attachment, ThreadItem};

type Loader = dyn Fn(Attachment) -> BoxFuture<'static, Result<Bytes>> + Send + Sync;

/// Makes messages for an agent of the items of a thread.
///
/// To change how one kind of item is converted, write your own [`ConvertThreadItems`].
#[derive(Clone, Default)]
pub struct ThreadItemConverter {
    loader: Option<Arc<Loader>>,
}

impl fmt::Debug for ThreadItemConverter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThreadItemConverter")
            .field("loads_files", &self.loader.is_some())
            .finish()
    }
}

impl ThreadItemConverter {
    /// A converter that gives the agent only images with an address.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A converter that loads the bytes of each file with this function.
    ///
    /// The id of a file comes from the browser. So make a converter for each request, with a function that knows who asks and reads
    /// only files of this person, up to a size of your choice.
    ///
    /// When the function fails, an image with a preview goes to the agent with its address, and another file is left out.
    pub fn with_loader<B>(load: impl Fn(Attachment) -> B + Send + Sync + 'static) -> Self
    where
        B: Future<Output = Result<Bytes>> + Send + 'static,
    {
        Self {
            loader: Some(Arc::new(move |attachment| Box::pin(load(attachment)))),
        }
    }

    /// The same as [`ConvertThreadItems::to_agent_input`], without an import of the trait.
    ///
    /// # Errors
    ///
    /// An address has a wrong form, or the items are not all of one thread.
    pub async fn to_agent_input(&self, items: &[ThreadItem]) -> Result<Vec<Message>> {
        ConvertThreadItems::to_agent_input(self, items).await
    }
}

impl ConvertThreadItems for ThreadItemConverter {
    fn attachment_to_message_content<'a>(
        &'a self,
        _item: &'a ThreadItem,
        attachment: &'a Attachment,
    ) -> BoxFuture<'a, Result<Option<Content>>> {
        Box::pin(async move {
            // The id and the type of an unknown file have no known place.
            if let (Some(load), Some(media_type)) = (&self.loader, attachment.mime_type()) {
                match load(attachment.clone()).await {
                    Ok(bytes) => return Ok(Some(Content::data(bytes, plain_type(media_type)))),
                    Err(error) => {
                        tracing::warn!(kind = ?error.kind(), "a file of a message did not load");
                    }
                }
            }
            preview(attachment)
        })
    }
}

/// Makes messages of items with the defaults of [`ThreadItemConverter`].
///
/// # Errors
///
/// An address has a wrong form, or the items are not all of one thread.
pub async fn simple_to_agent_input(items: &[ThreadItem]) -> Result<Vec<Message>> {
    ThreadItemConverter::new().to_agent_input(items).await
}
