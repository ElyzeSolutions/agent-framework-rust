//! Live sessions: a person and a model talk with each other over one open connection.
//!
//! A [`RealtimeClient`] opens a [`RealtimeSession`]. The program sends [`ClientMessage`]s, for example the next piece of sound, and
//! reads [`ServerMessage`]s at the same time.

mod items;
mod layers;
mod logged;
mod options;
mod received;
mod sent;

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, ModelCallInfo, ResponseStream};

pub use items::{AudioFormat, RealtimeItem};
pub use options::{
    RealtimeOptions, RealtimeResponseOptions, SessionKind, TranscriptionOptions, VoiceDetection,
};
pub use received::{
    Answered, AnsweredItem, Heard, Problem, ResponseStatus, Said, ServerBody, ServerMessage,
    ServerMessageKind,
};
pub use sent::{ClientAction, ClientMessage};

use crate::ServiceInfo;

/// The messages of the service, until the session ends.
pub type RealtimeStream = ResponseStream<ServerMessage, ()>;

/// Opens live sessions.
pub trait RealtimeClient: Send + Sync {
    /// The service behind this client.
    fn info(&self) -> &ServiceInfo;

    /// Connects and sends the options. The session can be used at once.
    fn open(&self, request: RealtimeRequest) -> BoxFuture<'_, Result<Arc<dyn RealtimeSession>>>;
}

#[deny(clippy::missing_trait_methods)]
impl<T: RealtimeClient + ?Sized> RealtimeClient for Arc<T> {
    fn info(&self) -> &ServiceInfo {
        (**self).info()
    }

    fn open(&self, request: RealtimeRequest) -> BoxFuture<'_, Result<Arc<dyn RealtimeSession>>> {
        (**self).open(request)
    }
}

/// One open connection. When the last copy of it and its stream are dropped, the connection ends.
pub trait RealtimeSession: Send + Sync {
    /// The options that count now: the ones that the program sent, and later the ones that the service confirmed.
    fn options(&self) -> Option<Arc<RealtimeOptions>>;

    /// Sends one message. Several tasks can send at the same time, also while another one reads.
    fn send(&self, message: ClientMessage) -> BoxFuture<'_, Result<()>>;

    /// Reads the messages of the service.
    ///
    /// One reader at a time: a second one gets an error. After a reader is dropped, the next one goes on where it stopped. The
    /// stream ends without an error when the session was closed in order.
    fn receive(&self) -> RealtimeStream;

    /// Ends the session in order. A second call does nothing.
    fn close(&self) -> BoxFuture<'_, Result<()>>;
}

/// Asks for a session.
#[derive(Debug, Clone, Default)]
pub struct RealtimeRequest {
    /// The options. Without one that is set, the service keeps its own.
    pub options: Option<RealtimeOptions>,
    /// The run that this session belongs to, with its values, for example headers. Its stop also ends the session.
    pub call: ModelCallInfo,
}

impl RealtimeRequest {
    /// A session with these options.
    #[must_use]
    pub fn new(options: RealtimeOptions) -> Self {
        Self {
            options: Some(options),
            ..Self::default()
        }
    }
}
