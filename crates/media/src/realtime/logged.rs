//! Writes the messages of a live session to the log.

use std::sync::Arc;

use agent_framework_core::types::{Content, Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, StreamWatch};
use tracing::{debug, warn};

use super::{
    ClientAction, ClientMessage, RealtimeClient, RealtimeOptions, RealtimeRequest, RealtimeSession,
    RealtimeStream, ServerBody, ServerMessage,
};
use crate::ServiceInfo;
use crate::private::trace_private;

pub(super) struct Logged(pub(super) Arc<dyn RealtimeClient>);

impl RealtimeClient for Logged {
    fn info(&self) -> &ServiceInfo {
        self.0.info()
    }

    fn open(&self, request: RealtimeRequest) -> BoxFuture<'_, Result<Arc<dyn RealtimeSession>>> {
        Box::pin(async move {
            debug!("The live session opens.");
            trace_private!(options = ?request.options, "The options of the live session.");
            let session = self.0.open(request).await;
            let session = session.inspect_err(|error| failed("open", error))?;
            Ok(Arc::new(LoggedSession(session)) as Arc<dyn RealtimeSession>)
        })
    }
}

struct LoggedSession(Arc<dyn RealtimeSession>);

impl RealtimeSession for LoggedSession {
    fn options(&self) -> Option<Arc<RealtimeOptions>> {
        self.0.options()
    }

    fn send(&self, message: ClientMessage) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let operation = message.action.name();
            debug!(operation, "A message to the live session.");
            trace_private!(
                operation,
                id = message.id,
                text = text_to(&message.action),
                "The message to the live session."
            );
            let sent = self.0.send(message).await;
            match &sent {
                Ok(()) => debug!(operation, "The message to the live session is sent."),
                Err(error) => failed("send", error),
            }
            sent
        })
    }

    fn receive(&self) -> RealtimeStream {
        debug!("A reader of the live session starts.");
        self.0.receive().watch(LogWatch)
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        debug!("The live session closes.");
        self.0.close()
    }
}

struct LogWatch;

impl StreamWatch<ServerMessage, ()> for LogWatch {
    fn update(&mut self, message: ServerMessage) -> BoxFuture<'_, Result<ServerMessage>> {
        debug!(kind = %message.kind, "A message of the live session.");
        trace_private!(
            kind = %message.kind,
            id = message.id,
            text = text_of(&message.body),
            "The message of the live session."
        );
        Box::pin(std::future::ready(Ok(message)))
    }

    fn end(&mut self, end: Result<()>) -> BoxFuture<'_, Result<()>> {
        match &end {
            Ok(()) => debug!("The live session is over."),
            Err(error) => failed("receive", error),
        }
        Box::pin(std::future::ready(end))
    }
}

/// The text of an error can be private.
fn failed(operation: &str, error: &Error) {
    let kind = error.kind();
    if kind == ErrorKind::Cancelled {
        debug!(operation, "The live session was stopped.");
    } else {
        warn!(operation, ?kind, "The live session failed.");
    }
}

/// The words of a message, without its sound.
fn text_to(action: &ClientAction) -> Option<String> {
    match action {
        ClientAction::UpdateSession(options) => options.instructions.clone(),
        ClientAction::Respond(options) => options.instructions.clone(),
        ClientAction::AddItem { item, .. } => Some(words(&item.contents)),
        ClientAction::AppendAudio(_) | ClientAction::CommitAudio | ClientAction::Raw(_) => None,
    }
}

fn text_of(body: &ServerBody) -> Option<String> {
    match body {
        ServerBody::Heard(heard) => heard.text.clone(),
        ServerBody::Said(said) => said.text.clone(),
        ServerBody::Item(item) => item.item.as_ref().map(|item| words(&item.contents)),
        ServerBody::Problem(problem) => problem
            .error
            .as_ref()
            .and_then(Content::as_error)
            .and_then(|error| error.message.clone()),
        ServerBody::Raw | ServerBody::Response(_) => None,
    }
}

fn words(contents: &[Content]) -> String {
    let texts = contents.iter().filter_map(Content::as_text);
    texts.collect::<Vec<_>>().join(" ")
}
