//! What several of these tests use.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_clients::{Attempt, FailoverClient, Router, RoutingContext};
use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Error, ErrorKind, Message, Result,
};
use agent_framework_core::{
    BoxFuture, ChatClient, ChatOptions, ChatRequest, ChatStream, ClientInfo, Delivery, StopToken,
};
use agent_framework_testkit::{FakeClient, in_time, update};
use futures_util::StreamExt as _;

pub type Shared = Arc<dyn ChatClient>;

pub fn shared(client: &FakeClient) -> Shared {
    Arc::new(client.clone())
}

pub fn failure(text: &str) -> Error {
    Error::new(ErrorKind::ChatClient, text)
}

/// A model that always fails with the same error.
pub fn failing(error: &Error) -> FakeClient {
    FakeClient::new(vec![error.clone(); 10])
}

pub fn part(text: &str) -> ChatResponseUpdate {
    update(vec![agent_framework_core::types::Content::text(text)])
}

/// Both ways to ask for an answer.
pub const WAYS: [Delivery; 2] = [Delivery::Whole, Delivery::Streamed];

pub fn request(text: &str, options: ChatOptions, delivery: Delivery) -> ChatRequest {
    ChatRequest::new(vec![Message::user(text)], options).with_delivery(delivery)
}

/// Reads the updates and the end.
pub async fn read(mut stream: ChatStream) -> (Vec<ChatResponseUpdate>, Result<ChatResponse>) {
    in_time(async {
        let mut updates = Vec::new();
        while let Some(update) = stream.next().await {
            match update {
                Ok(update) => updates.push(update),
                Err(error) => return (updates, Err(error)),
            }
        }
        (updates, stream.finish().await)
    })
    .await
}

pub async fn say_hi(client: &dyn ChatClient, delivery: Delivery) -> Result<ChatResponse> {
    let request = request("hi", ChatOptions::default(), delivery);
    in_time(client.respond(request).finish()).await
}

pub async fn say_hi_until(
    client: &dyn ChatClient,
    delivery: Delivery,
    stop: &StopToken,
) -> Result<ChatResponse> {
    let mut request = request("hi", ChatOptions::default(), delivery);
    request.call.stop = stop.clone();
    in_time(client.respond(request).finish()).await
}

type Select = dyn Fn(&mut RoutingContext, usize) -> Result<Shared> + Send + Sync;
type Finished = dyn Fn(&RoutingContext, &Attempt, bool) -> Result<()> + Send + Sync;

/// A router that asks the functions of a test and remembers what it saw.
#[derive(Clone)]
pub struct TestRouter {
    select: Arc<Select>,
    finished: Arc<Finished>,
    selections: Arc<AtomicUsize>,
    ends: Arc<Mutex<Vec<(Attempt, bool)>>>,
}

impl TestRouter {
    /// The function gets the number of the selection, from 1.
    pub fn new(
        select: impl Fn(&mut RoutingContext, usize) -> Result<Shared> + Send + Sync + 'static,
    ) -> Self {
        Self {
            select: Arc::new(select),
            finished: Arc::new(|_, _, _| Ok(())),
            selections: Arc::default(),
            ends: Arc::default(),
        }
    }

    /// Always the same client.
    pub fn only(client: &Shared) -> Self {
        let client = Arc::clone(client);
        Self::new(move |_, _| Ok(Arc::clone(&client)))
    }

    /// The first client one time, and then the second one.
    pub fn first_then(first: &Shared, second: &Shared) -> Self {
        let clients = [Arc::clone(first), Arc::clone(second)];
        Self::new(move |_, number| Ok(Arc::clone(&clients[(number - 1).min(1)])))
    }

    pub fn finished(
        mut self,
        finished: impl Fn(&RoutingContext, &Attempt, bool) -> Result<()> + Send + Sync + 'static,
    ) -> Self {
        self.finished = Arc::new(finished);
        self
    }

    pub fn failover(&self) -> FailoverClient {
        FailoverClient::new(self.clone(), ClientInfo::default())
    }

    pub fn selections(&self) -> usize {
        self.selections.load(Ordering::SeqCst)
    }

    /// Each end with its word whether it is the last one.
    pub fn ends(&self) -> Vec<(Attempt, bool)> {
        self.ends.lock().unwrap().clone()
    }

    /// The only end, which must be the last one.
    pub fn only_end(&self) -> Attempt {
        let ends = self.ends();
        let [(attempt, true)] = ends.as_slice() else {
            panic!("expected one last end, got {ends:?}");
        };
        attempt.clone()
    }
}

impl Router for TestRouter {
    fn select<'a>(&'a self, context: &'a mut RoutingContext) -> BoxFuture<'a, Result<Shared>> {
        Box::pin(async {
            let number = self.selections.fetch_add(1, Ordering::SeqCst) + 1;
            (self.select)(context, number)
        })
    }

    fn finished<'a>(
        &'a self,
        context: &'a mut RoutingContext,
        attempt: &'a Attempt,
        is_last: bool,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            self.ends.lock().unwrap().push((attempt.clone(), is_last));
            (self.finished)(context, attempt, is_last)
        })
    }
}

/// A client that counts how often somebody closed it.
#[derive(Clone, Default)]
pub struct Closing {
    inner: FakeClient,
    closed: Arc<AtomicUsize>,
}

impl Closing {
    pub fn closed(&self) -> usize {
        self.closed.load(Ordering::SeqCst)
    }
}

impl ChatClient for Closing {
    fn info(&self) -> &ClientInfo {
        self.inner.info()
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        self.inner.respond(request)
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async {
            self.closed.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
    }
}
