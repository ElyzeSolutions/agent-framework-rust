//! A live session without a service. The test plays the service.

use std::sync::{Arc, Mutex};

use agent_framework_clients::RealtimeToolClient;
use agent_framework_core::types::{Content, Error, FunctionResult, Result};
use agent_framework_core::{BoxFuture, Tool};
use agent_framework_media::ServiceInfo;
use agent_framework_media::realtime::{
    Answered, AnsweredItem, ClientAction, ClientMessage, RealtimeClient, RealtimeItem,
    RealtimeOptions, RealtimeRequest, RealtimeSession, RealtimeStream, ServerBody, ServerMessage,
    ServerMessageKind,
};
use agent_framework_testkit::in_time;
use futures_util::StreamExt as _;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

type Said = std::result::Result<ServerMessage, Error>;

/// The service. Copies are the same one.
#[derive(Clone)]
pub struct Service {
    info: ServiceInfo,
    /// Nothing stands here after the end.
    says: Arc<Mutex<Option<UnboundedSender<Said>>>>,
    heard: Arc<tokio::sync::Mutex<UnboundedReceiver<Said>>>,
    sent: Arc<Mutex<Vec<ClientMessage>>>,
    options: Arc<Mutex<Option<Arc<RealtimeOptions>>>>,
}

impl Service {
    pub fn new() -> Self {
        let (says, heard) = unbounded_channel();
        Self {
            info: ServiceInfo::default(),
            says: Arc::new(Mutex::new(Some(says))),
            heard: Arc::new(tokio::sync::Mutex::new(heard)),
            sent: Arc::default(),
            options: Arc::default(),
        }
    }

    /// Says these messages and ends.
    pub fn saying(messages: impl IntoIterator<Item = ServerMessage>) -> Self {
        let service = Self::new();
        for message in messages {
            service.say(message);
        }
        service.end();
        service
    }

    pub fn say(&self, message: ServerMessage) {
        self.push(Ok(message));
    }

    pub fn fail(&self, error: Error) {
        self.push(Err(error));
    }

    fn push(&self, said: Said) {
        let says = self.says.lock().unwrap();
        says.as_ref().unwrap().send(said).unwrap();
    }

    pub fn end(&self) {
        *self.says.lock().unwrap() = None;
    }

    pub fn sent(&self) -> Vec<ClientMessage> {
        self.sent.lock().unwrap().clone()
    }

    /// What the program sent, in short: the result of a call, or the name of the message.
    pub fn log(&self) -> Vec<String> {
        let log = self.sent().into_iter().map(|message| {
            let result = result_of(&message).map(|result| result.text().to_owned());
            result.unwrap_or_else(|| message.action.name().to_owned())
        });
        log.collect()
    }
}

/// The result of a tool in this message.
pub fn result_of(message: &ClientMessage) -> Option<FunctionResult> {
    match &message.action {
        ClientAction::AddItem { item, .. } => item.contents.first()?.as_function_result().cloned(),
        _ => None,
    }
}

impl RealtimeClient for Service {
    fn info(&self) -> &ServiceInfo {
        &self.info
    }

    fn open(&self, request: RealtimeRequest) -> BoxFuture<'_, Result<Arc<dyn RealtimeSession>>> {
        *self.options.lock().unwrap() = request.options.map(Arc::new);
        let session: Arc<dyn RealtimeSession> = Arc::new(self.clone());
        Box::pin(std::future::ready(Ok(session)))
    }
}

impl RealtimeSession for Service {
    fn options(&self) -> Option<Arc<RealtimeOptions>> {
        self.options.lock().unwrap().clone()
    }

    fn send(&self, message: ClientMessage) -> BoxFuture<'_, Result<()>> {
        self.sent.lock().unwrap().push(message);
        Box::pin(std::future::ready(Ok(())))
    }

    fn receive(&self) -> RealtimeStream {
        let heard = Arc::clone(&self.heard);
        RealtimeStream::generate(|out| async move {
            let mut heard = heard.lock().await;
            while let Some(said) = heard.recv().await {
                out.send(said?).await;
            }
            Ok(())
        })
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        self.end();
        Box::pin(std::future::ready(Ok(())))
    }
}

/// A message about something else.
pub fn note(id: &str) -> ServerMessage {
    ServerMessage::default().with_id(id)
}

/// The model calls tools in this answer.
pub fn calls(answer: &str, calls: Vec<Content>) -> ServerMessage {
    let item = AnsweredItem {
        response_id: Some(answer.to_owned()),
        output_index: Some(0),
        item: Some(RealtimeItem::new(calls)),
    };
    ServerMessage::new(
        ServerMessageKind::RESPONSE_ITEM_DONE,
        ServerBody::Item(item),
    )
}

/// One call, in an answer of its own.
pub fn call(id: &str, name: &str, arguments: &str) -> ServerMessage {
    calls(id, vec![Content::function_call(id, name, arguments)])
}

/// An answer begins or ends.
pub fn answer(kind: ServerMessageKind, id: &str) -> ServerMessage {
    let answer = Answered {
        response_id: Some(id.to_owned()),
        ..Answered::default()
    };
    ServerMessage::new(kind, ServerBody::Response(Box::new(answer)))
}

pub async fn open(client: &RealtimeToolClient, tools: Vec<Tool>) -> Arc<dyn RealtimeSession> {
    let options = RealtimeOptions {
        tools: Some(tools),
        ..RealtimeOptions::default()
    };
    client.open(RealtimeRequest::new(options)).await.unwrap()
}

/// Reads until the end.
pub async fn read(session: &dyn RealtimeSession) -> Vec<Said> {
    in_time(session.receive().collect()).await
}

/// Reads a session with these tools until the end.
pub async fn run(client: &RealtimeToolClient, tools: Vec<Tool>) -> Vec<Said> {
    read(open(client, tools).await.as_ref()).await
}
