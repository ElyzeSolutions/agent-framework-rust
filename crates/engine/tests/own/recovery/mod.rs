//! What stays when a run ends in the middle, and what the next run does with it.

mod budget;
mod call_gate;
mod context;
mod drops;
mod gate;
mod late;
mod resumed;
mod saves;
mod service;

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{ChatResponse, Content, Error, JsonMap, Message, Result};
use agent_framework_core::{
    BoxFuture, ClientInfo, ContextProvider, HistoryStore, Session, Tool, Turn,
};
use agent_framework_engine::LoopStream;
use agent_framework_testkit::{FakeClient, StrictPairs, in_time};
use futures_util::StreamExt as _;
use serde_json::json;
use tokio::sync::Notify;

use super::{call, gives, with_conversation};

/// Reads the stream until this is true.
async fn read_until(stream: &mut LoopStream, is_done: impl Fn() -> bool) {
    let read = async {
        while !is_done() {
            tokio::select! {
                update = stream.next() => {
                    update.expect("the run is not at its end").unwrap();
                }
                () = tokio::task::yield_now() => {}
            }
        }
    };
    in_time(read).await;
}

/// A tool that runs until the test lets it end.
fn held(name: &str, text: &'static str) -> (Tool, Arc<Notify>) {
    let end = Arc::new(Notify::new());
    let signal = Arc::clone(&end);
    let schema = json!({"type": "object"});
    let tool = Tool::with_schema(name, "", schema, move |_: JsonMap, _| {
        let signal = Arc::clone(&signal);
        async move {
            signal.notified().await;
            text
        }
    });
    (tool, end)
}

/// A model whose service keeps the conversation.
pub(super) fn storing(client: FakeClient) -> FakeClient {
    client.with_info(ClientInfo {
        stores_by_default: true,
        ..ClientInfo::default()
    })
}

/// A history that a test can break. All copies are the same history.
#[derive(Clone, Default)]
struct Broken(Arc<Mutex<Disk>>);

#[derive(Default)]
struct Disk {
    messages: Vec<Message>,
    loads: usize,
    saves: usize,
    /// The numbers of the loads and of the saves that fail, from 1.
    bad_loads: Vec<usize>,
    bad_saves: Vec<usize>,
}

impl Broken {
    fn new(bad_loads: &[usize], bad_saves: &[usize]) -> Self {
        Self(Arc::new(Mutex::new(Disk {
            bad_loads: bad_loads.to_vec(),
            bad_saves: bad_saves.to_vec(),
            ..Disk::default()
        })))
    }

    fn messages(&self) -> Vec<Message> {
        self.0.lock().unwrap().messages.clone()
    }
}

impl HistoryStore for Broken {
    fn id(&self) -> &'static str {
        "disk"
    }

    fn load<'a>(&'a self, _: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        let mut disk = self.0.lock().unwrap();
        disk.loads += 1;
        let result = if disk.bad_loads.contains(&disk.loads) {
            Err(Error::other("disk cannot read"))
        } else {
            Ok(disk.messages.clone())
        };
        Box::pin(std::future::ready(result))
    }

    fn save<'a>(&'a self, _: &'a Session, messages: &'a [Message]) -> BoxFuture<'a, Result<()>> {
        let mut disk = self.0.lock().unwrap();
        disk.saves += 1;
        let result = if disk.bad_saves.contains(&disk.saves) {
            Err(Error::other("disk is full"))
        } else {
            disk.messages.extend_from_slice(messages);
            Ok(())
        };
        Box::pin(std::future::ready(result))
    }
}

/// An answer with these calls, in this conversation.
pub(super) fn calls_on(conversation: Option<&str>, calls: Vec<Content>) -> ChatResponse {
    let answer = agent_framework_testkit::answer(calls);
    match conversation {
        Some(id) => with_conversation(answer, id),
        None => answer,
    }
}

/// Refuses broken pairs of calls and results in the complete request. The histories are outside of it.
struct Strict;

impl ContextProvider for Strict {
    fn id(&self) -> &'static str {
        "strict"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        turn.add_chat_middleware(StrictPairs);
        Box::pin(std::future::ready(Ok(())))
    }
}
