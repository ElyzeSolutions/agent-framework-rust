//! How the model clients of Agent Framework for Rust send their requests.
//!
//! A client writes the body of a request and reads the answer. Everything between is the job of a [`Transport`]: the address, the
//! credentials, headers of your program, retries, a limit for parallel requests, and accounting. [`HttpTransport`] is a ready one
//! for simple programs. Write your own when you need more; no change of the client is necessary.
//!
//! For the author of a client there are also [`open`], [`Login`], [`EventReader`], [`LineReader`], [`Form`], [`CachedCredential`], [`ServiceError`] and [`utc`].

mod cached;
mod credential;
mod error;
mod form;
mod lines;
mod login;
mod open;
mod options;
mod request;
mod response;
mod service_error;
mod socket;
mod time;

#[cfg(feature = "reqwest")]
mod reqwest_transport;
#[cfg(feature = "websocket")]
mod web_socket;

pub use cached::{AccessToken, CachedCredential, TokenSource};
pub use credential::{
    CredentialError, OneTenant, ScopedToken, TokenCredential, blocking_token, token_from,
};
pub use error::{TransportError, TransportErrorKind};
pub use form::Form;
pub use lines::{Event, EventReader, LineReader};
pub use login::{BearerToken, Login, fixed_token, secret_header};
pub use open::open;
pub use options::{CallOptions, ExtraHeaders, encoded};
pub use request::{CallInfo, HeaderNames, TransportRequest, has_media_type};
pub use response::{Body, TransportResponse};
pub use service_error::{ServiceError, header_text, request_id};
pub use socket::{Socket, SocketAnswer, SocketMessage, SocketReader, SocketWriter};
pub use time::{http_date, iso_time, parse_http_date, short_time, unix_nanos, utc};

#[cfg(feature = "reqwest")]
pub use reqwest_transport::HttpTransport;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// A future that a trait object can return.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Sends requests to one model service.
///
/// Rules for an implementation:
///
/// - Send the body as it is. The client does not read it again.
/// - Return each status that the service gives, also 4xx and 5xx, with its headers and its body. The client decides what it means.
///   Return an error only when there is no answer.
/// - A retry sends the same bytes again. It is allowed only before you return the answer. Nobody repeats a request after the first
///   part of the body went to the client.
/// - When the caller drops the future or the body, stop the request.
pub trait Transport: Send + Sync {
    /// Sends one request and returns when the head of the answer is there. The body follows as a stream.
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>>;

    /// Opens a web socket. The request is a GET without a body, and its path is below the same address.
    ///
    /// A transport around another one passes the call on, with the same headers as for a request. Without its own version, a transport
    /// has no web sockets.
    fn connect(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<SocketAnswer, TransportError>> {
        drop(request);
        let text = "this transport has no web sockets";
        let error = TransportError::new(TransportErrorKind::Other, text);
        Box::pin(std::future::ready(Err(error)))
    }

    /// The host of the service, for traces.
    fn server_address(&self) -> Option<&str> {
        None
    }
}

#[deny(clippy::missing_trait_methods)]
impl<T: Transport + ?Sized> Transport for Arc<T> {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        (**self).send(request)
    }

    fn connect(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<SocketAnswer, TransportError>> {
        (**self).connect(request)
    }

    fn server_address(&self) -> Option<&str> {
        (**self).server_address()
    }
}

// Crates of others, for their types in this interface. The README names the versions.
pub use bytes;
pub use http;
#[cfg(feature = "reqwest")]
pub use reqwest;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
