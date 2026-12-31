//! A service that talks over a web socket.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Poll, Waker};

use agent_framework_transport::{
    BoxFuture, Socket, SocketMessage, SocketWriter, TransportError, TransportErrorKind,
};
use futures_util::stream;
use serde_json::Value;

type Rule = Arc<dyn Fn(&Value) -> Vec<Value> + Send + Sync>;

#[derive(Clone, Copy, Default)]
enum End {
    /// More can come.
    #[default]
    Open,
    Closed,
    Broken(TransportErrorKind),
}

#[derive(Default)]
struct State {
    /// The messages of the service that nobody read.
    messages: VecDeque<SocketMessage>,
    /// How the connection ends after them.
    end: End,
    sent: Vec<Value>,
    rule: Option<Rule>,
    reader: Option<Waker>,
    is_closed: bool,
}

/// The service side of a web socket. Copies are the same connection.
#[derive(Clone, Default)]
pub struct FakeSocket(Arc<Mutex<State>>);

impl FakeSocket {
    /// A connection on which the service says nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn change(&self, change: impl FnOnce(&mut State)) {
        let reader = {
            let mut state = self.lock();
            change(&mut state);
            state.reader.take()
        };
        reader.into_iter().for_each(Waker::wake);
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sends one event of the service.
    pub fn say(&self, event: &Value) {
        self.say_text(event.to_string());
    }

    /// Sends a text that does not need to be JSON.
    pub fn say_text(&self, text: impl Into<String>) {
        let message = SocketMessage::Text(text.into());
        self.change(|state| state.messages.push_back(message));
    }

    /// Starts with these events of the service.
    #[must_use]
    pub fn saying(self, events: &[Value]) -> Self {
        for event in events {
            self.say(event);
        }
        self
    }

    /// Answers to each message of the program with the events of this function.
    #[must_use]
    pub fn answering(self, rule: impl Fn(&Value) -> Vec<Value> + Send + Sync + 'static) -> Self {
        self.lock().rule = Some(Arc::new(rule));
        self
    }

    /// The service closes the connection after its events.
    pub fn end(&self) {
        self.change(|state| state.end = End::Closed);
    }

    /// The connection breaks after the events of the service.
    pub fn fail(&self, kind: TransportErrorKind) {
        self.change(|state| state.end = End::Broken(kind));
    }

    /// The messages of the program so far.
    #[must_use]
    pub fn sent(&self) -> Vec<Value> {
        self.lock().sent.clone()
    }

    /// True when the program closed the connection.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.lock().is_closed
    }

    pub(crate) fn open(&self) -> Socket {
        let service = self.clone();
        let messages = stream::poll_fn(move |context| {
            let mut state = service.lock();
            if let Some(message) = state.messages.pop_front() {
                return Poll::Ready(Some(Ok(message)));
            }
            match state.end {
                End::Open => {}
                End::Closed => return Poll::Ready(None),
                End::Broken(kind) => return Poll::Ready(Some(Err(broken(kind)))),
            }
            state.reader = Some(context.waker().clone());
            Poll::Pending
        });
        Socket::new(messages, Writer(self.clone()))
    }
}

fn broken(kind: TransportErrorKind) -> TransportError {
    TransportError::new(kind, "the fake connection breaks")
}

struct Writer(FakeSocket);

impl SocketWriter for Writer {
    fn send(&mut self, message: SocketMessage) -> BoxFuture<'_, Result<(), TransportError>> {
        Box::pin(async move {
            if self.0.is_closed() || matches!(self.0.lock().end, End::Broken(_)) {
                return Err(broken(TransportErrorKind::Interrupted));
            }
            let event = match message {
                SocketMessage::Text(text) => serde_json::from_str(&text).unwrap_or_default(),
                SocketMessage::Binary(_) => Value::Null,
            };
            let rule = self.0.lock().rule.clone();
            let answers = rule.map_or_else(Vec::new, |rule| rule(&event));
            self.0.lock().sent.push(event);
            for answer in &answers {
                self.0.say(answer);
            }
            Ok(())
        })
    }

    fn close(&mut self) -> BoxFuture<'_, Result<(), TransportError>> {
        Box::pin(async move {
            self.0.change(|state| {
                state.is_closed = true;
                if matches!(state.end, End::Open) {
                    state.end = End::Closed;
                }
            });
            Ok(())
        })
    }
}
