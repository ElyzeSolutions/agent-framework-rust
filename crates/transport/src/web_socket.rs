//! A web socket over a connection of `reqwest`.

use std::time::Duration;

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt as _, StreamExt as _, stream};
use http::header::{
    CONNECTION, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY, SEC_WEBSOCKET_VERSION, UPGRADE,
};
use http::{StatusCode, Version};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::client::generate_key;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role};
use tokio_tungstenite::tungstenite::{Error, Message};

use crate::reqwest_transport::{broken, response};
use crate::{
    BoxFuture, Socket, SocketAnswer, SocketMessage, SocketWriter, TransportError,
    TransportErrorKind,
};

type Connection = WebSocketStream<reqwest::Upgraded>;

/// Asks the service to turn the connection into a web socket. `idle` counts for the body of a refusal.
pub(crate) async fn open(
    request: reqwest::RequestBuilder,
    idle: Duration,
) -> Result<SocketAnswer, TransportError> {
    let key = generate_key();
    let request = request
        .version(Version::HTTP_11)
        .header(CONNECTION, "Upgrade")
        .header(UPGRADE, "websocket")
        .header(SEC_WEBSOCKET_VERSION, "13")
        .header(SEC_WEBSOCKET_KEY, &key);
    let answer = request.send().await.map_err(broken)?;
    if answer.status() != StatusCode::SWITCHING_PROTOCOLS {
        return Ok(SocketAnswer::Refused(response(answer, idle)));
    }
    // Without the right answer to the key, a cache between us can have answered.
    let accept = answer.headers().get(SEC_WEBSOCKET_ACCEPT);
    if accept.is_none_or(|accept| accept.as_bytes() != derive_accept_key(key.as_bytes()).as_bytes())
    {
        return Err(TransportError::new(
            TransportErrorKind::Connect,
            "the model service did not open the web socket in the right way",
        ));
    }
    let connection = answer.upgrade().await.map_err(broken)?;
    let connection = WebSocketStream::from_raw_socket(connection, Role::Client, None).await;
    let (writer, reader) = connection.split();
    let messages = stream::unfold(reader, next);
    Ok(SocketAnswer::Open(Socket::new(messages, Writer(writer))))
}

type Read = SplitStream<Connection>;

/// The reader stops after an error.
async fn next(mut reader: Read) -> Option<(Result<SocketMessage, TransportError>, Read)> {
    loop {
        let message = match reader.next().await? {
            Ok(Message::Text(text)) => SocketMessage::Text(text.as_str().to_owned()),
            Ok(Message::Binary(bytes)) => SocketMessage::Binary(bytes),
            Ok(Message::Close(frame)) => {
                let error = frame.and_then(|frame| closed(&frame));
                return error.map(|error| (Err(error), reader));
            }
            // The library answers to a ping.
            Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_)) => continue,
            Err(Error::ConnectionClosed | Error::AlreadyClosed) => return None,
            Err(error) => return Some((Err(interrupted(error)), reader)),
        };
        return Some((Ok(message), reader));
    }
}

/// The service closes with a code when something is wrong. Its text can be private.
fn closed(frame: &CloseFrame) -> Option<TransportError> {
    let is_in_order = matches!(
        frame.code,
        CloseCode::Normal | CloseCode::Away | CloseCode::Status
    );
    let text = format!(
        "the model service closed the connection with the code {}",
        u16::from(frame.code)
    );
    (!is_in_order).then(|| TransportError::new(TransportErrorKind::Interrupted, text))
}

fn interrupted(error: Error) -> TransportError {
    let (kind, text) = match &error {
        Error::Capacity(_) => (
            TransportErrorKind::TooLong,
            "a message of the model service is too long",
        ),
        _ => (
            TransportErrorKind::Interrupted,
            "the connection to the model service broke",
        ),
    };
    TransportError::new(kind, text).with_source(error)
}

struct Writer(SplitSink<Connection, Message>);

impl SocketWriter for Writer {
    fn send(&mut self, message: SocketMessage) -> BoxFuture<'_, Result<(), TransportError>> {
        let message = match message {
            SocketMessage::Text(text) => Message::Text(text.into()),
            SocketMessage::Binary(bytes) => Message::Binary(bytes),
        };
        Box::pin(async move { self.0.send(message).await.map_err(interrupted) })
    }

    fn close(&mut self) -> BoxFuture<'_, Result<(), TransportError>> {
        Box::pin(async move {
            match self.0.close().await {
                Ok(()) | Err(Error::ConnectionClosed | Error::AlreadyClosed) => Ok(()),
                Err(error) => Err(interrupted(error)),
            }
        })
    }
}
