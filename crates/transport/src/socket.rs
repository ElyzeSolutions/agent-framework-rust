//! An open connection in both directions, for services that talk with the program for a while.

use std::fmt;
use std::pin::Pin;
use std::task::{Context, Poll};

use bytes::Bytes;
use futures_core::Stream;

use crate::{BoxFuture, TransportError, TransportResponse};

/// One message of a web socket.
#[derive(Clone, PartialEq, Eq)]
pub enum SocketMessage {
    /// A text, mostly JSON.
    Text(String),
    /// Bytes.
    Binary(Bytes),
}

/// A message can hold the words of a person, so only its size is shown.
impl fmt::Debug for SocketMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => write!(f, "Text({} bytes)", text.len()),
            Self::Binary(bytes) => write!(f, "Binary({} bytes)", bytes.len()),
        }
    }
}

/// Sends the messages of a web socket.
pub trait SocketWriter: Send {
    /// Sends one message. When the caller drops the future, the message is sent as a whole or not at all.
    fn send(&mut self, message: SocketMessage) -> BoxFuture<'_, Result<(), TransportError>>;

    /// Says that nothing comes any more. The other side then ends its messages.
    fn close(&mut self) -> BoxFuture<'_, Result<(), TransportError>>;
}

type Messages = Pin<Box<dyn Stream<Item = Result<SocketMessage, TransportError>> + Send>>;

/// The messages of the service, in their order. They end without an error when a side closed the connection in order.
/// After an error, and after the end, nothing comes any more.
pub struct SocketReader(Option<Messages>);

impl Stream for SocketReader {
    type Item = Result<SocketMessage, TransportError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let Some(messages) = &mut self.0 else {
            return Poll::Ready(None);
        };
        let next = std::task::ready!(messages.as_mut().poll_next(cx));
        if !matches!(next, Some(Ok(_))) {
            self.0 = None;
        }
        Poll::Ready(next)
    }
}

impl fmt::Debug for SocketReader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SocketReader")
    }
}

/// An open web socket. It ends when both halves are dropped.
#[non_exhaustive]
pub struct Socket {
    /// Reads.
    pub reader: SocketReader,
    /// Writes.
    pub writer: Box<dyn SocketWriter>,
}

impl Socket {
    /// Puts the two halves together.
    pub fn new(
        messages: impl Stream<Item = Result<SocketMessage, TransportError>> + Send + 'static,
        writer: impl SocketWriter + 'static,
    ) -> Self {
        Self {
            reader: SocketReader(Some(Box::pin(messages))),
            writer: Box::new(writer),
        }
    }
}

impl fmt::Debug for Socket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Socket")
    }
}

/// What the service says to a program that wants a web socket.
#[derive(Debug)]
pub enum SocketAnswer {
    /// The connection is open.
    Open(Socket),
    /// The service refused, for example because of a wrong key.
    Refused(TransportResponse),
}
