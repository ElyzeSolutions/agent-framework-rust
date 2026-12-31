//! The clients for images, speech, live sessions, files and vector stores.
//!
//! - [`OpenAiImageGenerator`] makes and changes images.
//! - [`OpenAiSpeechToTextClient`] writes down what somebody says, or translates it to English.
//! - [`OpenAiTextToSpeechClient`] reads a text aloud.
//! - [`OpenAiRealtimeClient`] opens live sessions with speech.
//! - [`OpenAiFileClient`] keeps files, also in a container of the code interpreter.
//! - [`OpenAiVectorStoreClient`] makes files ready for the file search.
//!
//! All of them have the settings of the other clients. The contracts are in the crate `agent-framework-rust-media`.
//!
//! The open options (`extra`) go into the request as they are and win over the other options. Only `extra_headers`, `extra_query` and
//! `timeout` (in seconds) are about the request itself.

mod connection;
mod files;
mod form;
mod images;
mod listen;
mod pages;
mod realtime;
mod speak;
mod start;
mod stores;
mod usage;

pub use files::{FilesApi, OpenAiFileClient, OpenAiFileClientBuilder};
pub use images::{ImagesApi, OpenAiImageGenerator, OpenAiImageGeneratorBuilder};
pub use listen::{OpenAiSpeechToTextClient, OpenAiSpeechToTextClientBuilder, SpeechToTextApi};
pub use realtime::{OpenAiRealtimeClient, OpenAiRealtimeClientBuilder, RealtimeApi};
pub use speak::{OpenAiTextToSpeechClient, OpenAiTextToSpeechClientBuilder, TextToSpeechApi};
pub use stores::{OpenAiVectorStoreClient, OpenAiVectorStoreClientBuilder, VectorStoresApi};

/// Writes what all clients of this module have: how to make one, and what it knows about its service.
macro_rules! client {
    ($client:ident, $builder:ident, $own:ident, $api:expr, $work:literal) => {
        #[doc = concat!("Makes an [`", stringify!($client), "`].")]
        pub type $builder = $crate::client::ClientBuilder<$own>;

        impl $client {
            /// Starts to make a client.
            #[must_use]
            pub fn builder() -> $builder {
                $builder::default()
            }

            /// A client with all its settings from the environment of the process.
            ///
            /// # Errors
            ///
            /// A setting is missing.
            pub fn from_environment() -> agent_framework_core::types::Result<Self> {
                Self::builder().build()
            }

            /// The settings that the client found. There is no key in them.
            #[must_use]
            pub fn service(&self) -> &$crate::client::Service {
                &self.0.sender.service
            }
        }

        impl std::fmt::Debug for $client {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_tuple(stringify!($client))
                    .field(self.service())
                    .finish()
            }
        }

        impl $builder {
            fn open(
                self,
            ) -> agent_framework_core::types::Result<(
                std::sync::Arc<$crate::media::connection::Connection>,
                $own,
            )> {
                let (sender, own) = self.connect($api)?;
                let connection = $crate::media::connection::Connection::new(sender, $work);
                Ok((std::sync::Arc::new(connection), own))
            }
        }
    };
}

use client;
