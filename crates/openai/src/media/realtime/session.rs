//! One open session.

use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, StopToken};
use agent_framework_media::realtime::{
    ClientAction, ClientMessage, RealtimeOptions, RealtimeSession, RealtimeStream,
};
use agent_framework_transport::{Socket, SocketMessage, SocketReader, SocketWriter};
use bytes::Bytes;
use futures_util::StreamExt as _;
use futures_util::lock;

use super::{read, sent_model, write};
use crate::media::connection::{Connection, until_stop, wrong};

pub(super) struct Session {
    connection: Arc<Connection>,
    writer: lock::Mutex<Box<dyn SocketWriter>>,
    reader: Arc<lock::Mutex<SocketReader>>,
    options: Arc<Mutex<Option<Arc<RealtimeOptions>>>>,
    stop: StopToken,
}

impl Session {
    pub(super) fn new(connection: Arc<Connection>, socket: Socket, stop: StopToken) -> Self {
        Self {
            connection,
            writer: lock::Mutex::new(socket.writer),
            reader: Arc::new(lock::Mutex::new(socket.reader)),
            options: Arc::default(),
            stop,
        }
    }

    /// Sends the first options.
    pub(super) async fn start(&self, options: &RealtimeOptions) -> Result<()> {
        let event = write::event(&ClientMessage::update_session(sent_model(options)))?;
        self.write(event).await?;
        self.note(options);
        Ok(())
    }

    fn note(&self, options: &RealtimeOptions) {
        let mut known = self.options.lock().unwrap_or_else(PoisonError::into_inner);
        let mut all = known.as_deref().cloned().unwrap_or_default();
        all.update(options);
        *known = Some(Arc::new(all));
    }

    async fn write(&self, event: String) -> Result<()> {
        let mut writer = self.writer.lock().await;
        let sent = writer.send(SocketMessage::Text(event)).await;
        sent.map_err(|error| self.connection.broken(error))
    }
}

impl RealtimeSession for Session {
    fn options(&self) -> Option<Arc<RealtimeOptions>> {
        let options = self.options.lock();
        options.unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn send(&self, message: ClientMessage) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let event = write::event(&message)?;
            if let ClientAction::UpdateSession(options) = &message.action {
                // The next message of the service can already belong to the new options.
                self.note(options);
            }
            until_stop(&self.stop, self.write(event)).await
        })
    }

    fn receive(&self) -> RealtimeStream {
        let reader = Arc::clone(&self.reader);
        let options = Arc::clone(&self.options);
        let connection = Arc::clone(&self.connection);
        let mut stream = RealtimeStream::generate(|out| async move {
            let mut reader = reader
                .try_lock_owned()
                .ok_or_else(|| wrong("Somebody else reads this live session already."))?;
            while let Some(message) = reader.next().await {
                let text = match message.map_err(|error| connection.broken(error))? {
                    SocketMessage::Text(text) => Bytes::from(text),
                    SocketMessage::Binary(bytes) => bytes,
                };
                let message = read::message(text, &options);
                out.send(message.map_err(|error| connection.explain(error))?)
                    .await;
            }
            Ok(())
        });
        stream.follow(&self.stop);
        stream
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let mut writer = self.writer.lock().await;
            let closed = writer.close().await;
            closed.map_err(|error| self.connection.broken(error))
        })
    }
}
