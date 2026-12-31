//! The side of the worker. The turn must not wait long for a slow store, and it must not end because of it.

use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use agent_framework_core::StopToken;
use agent_framework_core::types::AgentResponseUpdate;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::timeout;

use super::{LiveChannel, LiveEvent, LiveKind, update_without_raw};
use crate::journal::TurnKey;

/// So many events wait for a slow store.
const QUEUE: usize = 256;
/// So many of them go out together.
const BATCH: usize = 64;
/// The turn waits so long for a free place. After that, events are lost until there is one.
const PATIENCE: Duration = Duration::from_secs(1);
/// One call of the store.
const CALL: Duration = Duration::from_secs(3);
/// So often the worker looks whether somebody wants to stop the turn.
const LOOK: Duration = Duration::from_millis(500);

/// Sends the events of one run of a turn.
struct LiveSink {
    run: Run,
    queue: mpsc::Sender<LiveEvent>,
    pump: Pump,
    /// An event found no place.
    is_behind: AtomicBool,
}

/// Who writes the events.
#[derive(Clone)]
struct Run {
    id: String,
    order: u64,
}

impl Run {
    fn event(&self, kind: LiveKind) -> LiveEvent {
        LiveEvent::new(self.id.as_str(), kind).with_order(self.order)
    }
}

/// The task ends with the turn.
struct Pump(JoinHandle<()>);

impl Drop for Pump {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl LiveSink {
    fn open(channel: Arc<dyn LiveChannel>, turn: TurnKey, order: u64) -> Self {
        let (queue, events) = mpsc::channel(QUEUE);
        let id = uuid::Uuid::new_v4().simple().to_string();
        let run = Run { id, order };
        let pump = pump(channel, turn, run.clone(), events);
        Self {
            run,
            queue,
            pump: Pump(tokio::spawn(pump)),
            is_behind: AtomicBool::new(false),
        }
    }

    async fn end(self, answer: String) {
        let end = self.run.event(LiveKind::Ended).with_answer(answer);
        self.send(end).await;
        let Self {
            queue, mut pump, ..
        } = self;
        drop(queue);
        let _is_late = timeout(CALL, &mut pump.0).await;
    }

    async fn send(&self, event: LiveEvent) {
        if self.is_behind.load(Ordering::Relaxed) {
            if self
                .queue
                .try_send(self.run.event(LiveKind::Missing))
                .is_err()
            {
                return;
            }
            self.is_behind.store(false, Ordering::Relaxed);
        }
        let sent = timeout(PATIENCE, self.queue.send(event)).await;
        if !matches!(sent, Ok(Ok(()))) {
            self.is_behind.store(true, Ordering::Relaxed);
        }
    }
}

/// Brings the events to the store. Several of them go together when the store is slower than the model.
async fn pump(
    channel: Arc<dyn LiveChannel>,
    turn: TurnKey,
    run: Run,
    mut events: mpsc::Receiver<LiveEvent>,
) {
    let mut is_lost = false;
    loop {
        let mut batch = Vec::new();
        if is_lost {
            batch.push(run.event(LiveKind::Missing));
        }
        if events.recv_many(&mut batch, BATCH).await == 0 {
            return;
        }
        let failure = match timeout(CALL, channel.push(&turn, batch)).await {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(format!("{:?}", error.kind())),
            Err(_) => Some("TimedOut".to_owned()),
        };
        if let Some(kind) = &failure
            && !is_lost
        {
            tracing::warn!(kind, "a part of the live text of a durable turn is lost");
        }
        is_lost = failure.is_some();
    }
}

/// The two ways of one run of a turn: its events go out, and the wish to stop comes in.
pub(crate) struct LiveTurn {
    channel: Arc<dyn LiveChannel>,
    turn: TurnKey,
    sink: LiveSink,
    stop: StopToken,
}

impl LiveTurn {
    /// Tells the readers that the agent starts. When somebody asked for the stop before, the token has it already.
    /// `order` is higher for a later run of the turn.
    pub(crate) async fn open(channel: Arc<dyn LiveChannel>, turn: TurnKey, order: u64) -> Self {
        let live = Self {
            sink: LiveSink::open(Arc::clone(&channel), turn.clone(), order),
            channel,
            turn,
            stop: StopToken::new(),
        };
        if live.is_asked().await == Some(true) {
            live.fire();
        }
        live.sink.send(live.sink.run.event(LiveKind::Started)).await;
        live
    }

    /// The token for the run.
    pub(crate) fn token(&self) -> StopToken {
        self.stop.clone()
    }

    pub(crate) async fn update(&self, update: &AgentResponseUpdate) {
        let update = update_without_raw(update);
        let event = self.sink.run.event(LiveKind::Update(Box::new(update)));
        self.sink.send(event).await;
    }

    /// Sends the end with the digest of the answer, and waits a moment for all that is on its way.
    pub(crate) async fn end(self, answer: String) {
        self.sink.end(answer).await;
    }

    fn fire(&self) {
        self.stop.stop("The turn was stopped.");
    }

    /// A store without an answer says nothing.
    async fn is_asked(&self) -> Option<bool> {
        let asked = timeout(CALL, self.channel.is_stopped(&self.turn)).await;
        asked.ok()?.ok()
    }

    /// Stops the run when somebody asks for it. It looks until the caller drops it.
    pub(crate) async fn watch(&self) -> Infallible {
        let mut is_told = false;
        while !self.stop.is_stopped() {
            tokio::time::sleep(LOOK).await;
            match self.is_asked().await {
                Some(true) => self.fire(),
                Some(false) => is_told = false,
                None if is_told => {}
                None => {
                    is_told = true;
                    tracing::warn!(
                        "nobody can stop a durable turn now, because its live channel does not answer"
                    );
                }
            }
        }
        std::future::pending().await
    }
}
