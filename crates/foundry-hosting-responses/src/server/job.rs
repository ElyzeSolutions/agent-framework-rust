//! Runs one answer from its first event to its last one.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, JsonMap};
use agent_framework_foundry_hosting::{StoreError, StoreErrorKind, StoreResult, log_failure};
use agent_framework_hosting::TurnGuard;
use futures_util::FutureExt as _;
use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::exchange::{Exchange, Sink};
use super::records::Place;
use super::{Refusal, Server};
use crate::answer::{Answer, End, Head};
use crate::failure::{Failure, Result};
use crate::output::Output;

/// On an answer: the sandbox that writes it. After a restart of the same sandbox nobody writes it any more.
pub(super) const SANDBOX: &str = "_host_sandbox";
/// On an answer that can go on after a restart: its request without the input, and how many items the input has.
pub(super) const REQUEST: &str = "_host_request";
pub(super) const ITEMS: &str = "_host_request_items";

const TRIES: u32 = 3;
const PAUSE: Duration = Duration::from_millis(200);

/// How an answer starts.
#[derive(Debug)]
pub(super) enum Start {
    /// The items of the input for the store.
    New(Vec<JsonMap>),
    /// The answer as the store has it.
    Restored(JsonMap),
}

/// One answer that did not start yet.
pub(super) struct Job {
    pub(super) server: Arc<Server>,
    pub(super) exchange: Exchange,
    pub(super) head: Head,
    pub(super) start: Start,
    pub(super) sink: Sink,
    pub(super) place: Place,
    /// Nobody else can use the conversation meanwhile.
    pub(super) guard: Option<TurnGuard>,
    /// Gets the answer as soon as the store has it.
    pub(super) created: Option<oneshot::Sender<Value>>,
}

/// The end of the work, when the answer is not in the store.
fn storage_failure() -> End {
    End::Failed {
        code: "storage_error".to_owned(),
        message: "The response could not be saved.".to_owned(),
    }
}

impl Job {
    /// Runs the answer and gives its last state.
    pub(super) async fn run(self) -> Result<Value, Refusal> {
        let Self {
            server,
            exchange,
            head,
            start,
            sink,
            place,
            guard,
            created,
        } = self;
        let _open = server.open.start();
        let wants = sink.wants_events();
        let (mut answer, input) = match start {
            Start::New(input) => (Answer::new(head, wants), Some(input)),
            Start::Restored(stored) => (Answer::restored(head, stored, wants), None),
        };
        let work = Running {
            server: &server,
            exchange: &exchange,
            sink: &sink,
            place: &place,
        };
        let mut is_saved = exchange.mode.stored;
        let mut end = None;
        if let Some(input) = input {
            work.note(&mut answer);
            if is_saved && let Err(error) = work.create(&answer, input).await {
                is_saved = false;
                if created.is_none() && !wants {
                    return Err(work.not_created(error));
                }
                end = Some(work.failed_to_create(error));
            }
        }
        answer.start();
        place.record.show(&answer);
        sink.flush(&mut answer, &exchange.closing).await;
        if end.is_none()
            && let (Some(created), Some(now)) = (created, place.record.public())
        {
            // The caller can be gone already. The work goes on.
            let _ = created.send(now);
        }
        let (mut output, notes) = Output::new(answer, server.settings.consents.clone());
        let end = match end {
            Some(end) => Some(end),
            None => work.turn(&mut output, notes).await,
        };
        let usage = output.usage();
        let mut answer = output.answer;
        let has_ended = end.is_some();
        if let Some(end) = &end {
            answer.notes.remove(REQUEST);
            answer.notes.remove(ITEMS);
            answer.set_end(end, usage.clone());
        }
        // The caller sees the end only when it is saved. After a restart it is then still the same.
        if is_saved && let Err(error) = work.update(&answer).await {
            log_failure(
                &server.settings.telemetry,
                "Failed to persist a hosted response",
                &Error::from(error),
            );
            if has_ended {
                answer.set_end(&storage_failure(), usage);
                place.keep();
            }
        }
        place.record.show(&answer);
        // The caller can send its next turn as soon as it reads the end.
        drop(guard);
        if has_ended {
            answer.end_event();
        }
        sink.flush(&mut answer, &exchange.closing).await;
        let last = answer.public();
        drop(place);
        Ok(last)
    }
}

struct Running<'a> {
    server: &'a Server,
    exchange: &'a Exchange,
    sink: &'a Sink,
    place: &'a Place,
}

impl Running<'_> {
    /// Writes what a later start of this sandbox needs to know.
    fn note(&self, answer: &mut Answer) {
        let mode = self.exchange.mode;
        if !mode.stored {
            return;
        }
        let sandbox = self.server.config.now().session_id.clone();
        answer.notes.insert(SANDBOX.to_owned(), json!(sandbox));
        if mode.background && self.server.handler.can_resume() {
            let mut request = JsonMap::clone(&self.exchange.body);
            request.remove("input");
            let count = self.exchange.item_ids.len();
            answer
                .notes
                .insert(REQUEST.to_owned(), Value::Object(request));
            answer.notes.insert(ITEMS.to_owned(), json!(count));
        }
    }

    async fn create(&self, answer: &Answer, input: Vec<JsonMap>) -> StoreResult<()> {
        let exchange = self.exchange;
        let store = &self.server.store;
        store
            .create(
                &exchange.owner,
                answer.stored(),
                input,
                exchange.history.clone(),
            )
            .await
    }

    /// Writes the last state. The same state two times is the same as one time, so it tries again.
    async fn update(&self, answer: &Answer) -> StoreResult<()> {
        let stored = answer.stored();
        let mut tries = 1;
        loop {
            let done = self
                .server
                .store
                .update(&self.exchange.owner, stored.clone());
            match done.await {
                Err(error) if error.kind() == StoreErrorKind::Unavailable && tries < TRIES => {
                    tokio::time::sleep(PAUSE * tries).await;
                    tries += 1;
                }
                // Somebody deleted the answer.
                Err(error) if super::refusal::is_missing(&error) => return Ok(()),
                done => return done,
            }
        }
    }

    fn not_created(&self, error: StoreError) -> Refusal {
        if error.kind() == StoreErrorKind::Exists {
            return Refusal::id_in_use();
        }
        let what = "Failed to create a hosted response";
        Refusal::of_store(&self.server.settings.telemetry, what, error)
    }

    fn failed_to_create(&self, error: StoreError) -> End {
        if error.kind() == StoreErrorKind::Exists {
            return End::Failed {
                code: "response_id_conflict".to_owned(),
                message:
                    "A stored response with this response ID already exists; use a new response ID."
                        .to_owned(),
            };
        }
        let what = "Failed to create a hosted response";
        log_failure(&self.server.settings.telemetry, what, &Error::from(error));
        storage_failure()
    }

    /// The end of the answer. `None`: the server ends, and the answer goes on after its next start.
    async fn turn(&self, output: &mut Output, notes: Result<()>) -> Option<End> {
        let exchange = self.exchange;
        let turn = async {
            notes?;
            self.server.handler.turn(exchange, output, self.sink).await
        };
        // A panic of the program must not leave an answer that never ends.
        let end = AssertUnwindSafe(turn).catch_unwind().await;
        self.leave_toolboxes();
        let end = end.unwrap_or_else(|_| Err(Failure::broken("The agent panicked.")));
        let end = match end {
            _ if exchange.is_cancelled() => End::Cancelled,
            Ok(End::Paused) => {
                output.close(false);
                self.sink.flush(&mut output.answer, &exchange.closing).await;
                return None;
            }
            Ok(end) => {
                output.close_all(true);
                end
            }
            Err(failure) => {
                self.log(&failure);
                output.close_all(false);
                failure.to_end()
            }
        };
        output.drop_sources();
        if end != End::Cancelled {
            self.place.record.show(&output.answer);
        }
        self.sink.flush(&mut output.answer, &exchange.closing).await;
        Some(end)
    }

    /// Each request has its own connections to the toolboxes. The answer does not wait for their end.
    fn leave_toolboxes(&self) {
        let toolboxes = &self.server.settings.toolboxes;
        // Without an id of the call, all requests on your own machine share a connection.
        if toolboxes.toolboxes().is_empty() || self.exchange.context.call_id.is_none() {
            return;
        }
        let (toolboxes, values) = (toolboxes.clone(), self.exchange.values());
        tokio::spawn(async move {
            if let Err(error) = toolboxes.end_request(&values).await {
                tracing::warn!(kind = ?error.kind(), "a connection to a toolbox stays open after its request");
            }
        });
    }

    fn log(&self, failure: &Failure) {
        let what = match failure.phase() {
            Some(phase) => format!("Native Responses workflow failed during {phase}"),
            None => "Hosted Responses failure".to_owned(),
        };
        // A caller can name the answer, and then we find the reason here.
        let what = format!("{what} (response {})", self.exchange.id);
        if let Some(error) = failure.error() {
            log_failure(&self.server.settings.telemetry, &what, error);
        } else {
            // The text is for the caller and can have a word of the request, so the log has only the code.
            // Safe in a log: `what` has a text of the host and the id of the answer.
            tracing::error!(error_type = failure.code(), "{what}");
        }
    }
}
