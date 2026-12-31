//! Messages that arrive while a run works, and what is left of an answer that broke.

use std::sync::Mutex;

use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Error, ErrorKind, Message, Result,
};
use agent_framework_core::{BoxFuture, ChatStream, MessageSource, PartialRun, ResponseStream};
use futures_util::{FutureExt as _, StreamExt as _};
use tokio::sync::Notify;

/// Tells about a message only when somebody asks.
#[derive(Default)]
struct Silent(Mutex<Vec<(String, Message)>>);

impl MessageSource for Silent {
    fn receive(&self) -> BoxFuture<'_, Result<Vec<(String, Message)>>> {
        let messages = self.0.lock().unwrap().clone();
        Box::pin(std::future::ready(Ok(messages)))
    }

    fn acknowledge<'a>(&'a self, _: &'a [String]) -> BoxFuture<'a, Result<()>> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn close(&self) -> BoxFuture<'_, Result<bool>> {
        Box::pin(std::future::ready(Ok(true)))
    }
}

/// Tells at once that a message waits.
#[derive(Default)]
struct Bell(Silent, Notify);

impl MessageSource for Bell {
    fn receive(&self) -> BoxFuture<'_, Result<Vec<(String, Message)>>> {
        self.0.receive()
    }

    fn acknowledge<'a>(&'a self, ids: &'a [String]) -> BoxFuture<'a, Result<()>> {
        self.0.acknowledge(ids)
    }

    fn arrived(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.1.notified())
    }

    fn close(&self) -> BoxFuture<'_, Result<bool>> {
        self.0.close()
    }
}

#[test]
fn a_source_can_tell_that_a_message_waits() {
    let line = || vec![("1".to_owned(), Message::user("also Bern"))];
    let silent = Silent(Mutex::new(line()));
    assert_eq!(silent.arrived().now_or_never(), None);

    let bell = Bell::default();
    assert_eq!(bell.arrived().now_or_never(), None);
    bell.0.0.lock().unwrap().extend(line());
    bell.1.notify_one();
    assert_eq!(bell.arrived().now_or_never(), Some(()));
    let messages = bell.receive().now_or_never().unwrap().unwrap();
    assert_eq!(messages, line());
}

/// A service that breaks in the middle of its answer.
fn broken() -> ChatStream {
    ResponseStream::generate(|out| async move {
        out.send(ChatResponseUpdate::text_part("half")).await;
        Err::<ChatResponse, _>(Error::new(ErrorKind::ChatClient, "the line is cut"))
    })
}

#[tokio::test]
async fn the_error_has_the_text_of_the_answer_that_broke() {
    let mut stream = broken();
    let mut text = String::new();
    let error = loop {
        match stream.next().await.unwrap() {
            Ok(update) => text.push_str(&update.text()),
            Err(error) => break error,
        }
    };
    let error = error.with_detail(PartialRun {
        open_text: Some(text),
        model_calls: 1,
        ..PartialRun::default()
    });
    let left = error.detail::<PartialRun>().unwrap();
    assert_eq!(left.open_text.as_deref(), Some("half"));
    assert_eq!(left.messages, []);
    assert_eq!(PartialRun::default().open_text, None);
}
