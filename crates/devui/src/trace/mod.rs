//! The spans of a run for the list of traces on the screen.
//!
//! Each run gets only its own spans, also when several runs work at the same time: the run is a span too, and a span inside it finds the
//! list of the run through its parents.

mod layer;
mod span;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;
use tracing::Span;
use tracing_subscriber::Registry;
use tracing_subscriber::registry::LookupSpan as _;
use uuid::Uuid;

pub use layer::TraceLayer;

/// The most finished spans that wait for the reader. Then the oldest one goes.
const MOST: usize = 1000;

/// The finished spans of one run.
#[derive(Debug)]
struct Queue {
    trace_id: u128,
    response_id: String,
    entity_id: String,
    finished: Mutex<VecDeque<Value>>,
}

impl Queue {
    fn push(&self, span: Value) {
        let mut finished = self.finished.lock().unwrap_or_else(PoisonError::into_inner);
        if finished.len() >= MOST {
            finished.pop_front();
        }
        finished.push_back(span);
    }
}

/// Collects the spans of one run. The program needs a [`TraceLayer`], or else the list stays empty.
#[derive(Debug, Clone)]
pub struct Traces {
    queue: Arc<Queue>,
    span: Span,
}

impl Traces {
    /// Begins to collect.
    #[must_use]
    pub fn start(response_id: &str, entity_id: &str) -> Self {
        let span = tracing::info_span!("devui.run", response_id, entity_id);
        let queue = Arc::new(Queue {
            trace_id: Uuid::new_v4().as_u128(),
            response_id: response_id.to_owned(),
            entity_id: entity_id.to_owned(),
            finished: Mutex::default(),
        });
        span.with_subscriber(|(id, dispatch)| {
            let registry = dispatch.downcast_ref::<Registry>();
            if let Some(span) = registry.and_then(|registry| registry.span(id)) {
                span.extensions_mut().insert(Arc::clone(&queue));
            }
        });
        Self { queue, span }
    }

    /// The work of the run must happen in this span.
    #[must_use]
    pub const fn span(&self) -> &Span {
        &self.span
    }

    /// Takes the spans that ended since the last call.
    #[must_use]
    pub fn drain(&self) -> Vec<Value> {
        let mut finished = self
            .queue
            .finished
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        finished.drain(..).collect()
    }
}
