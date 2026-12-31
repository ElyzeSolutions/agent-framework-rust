//! What the requests of one run tell to the span of the run.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::types::{ChatResponse, UsageDetails};
use tracing::Span;
use tracing::span::Id;

/// The id of a conversation for the telemetry only. The model service never sees it.
///
/// Put it into the values of a run. It wins over the id of the session.
///
/// ```
/// use agent_framework_core::Values;
/// use agent_framework_telemetry::TelemetryConversation;
///
/// let values = Values::new().with(TelemetryConversation::new("ticket-7"));
/// # assert!(values.get::<TelemetryConversation>().is_some());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelemetryConversation(Arc<str>);

impl TelemetryConversation {
    /// This id.
    pub fn new(id: impl Into<Arc<str>>) -> Self {
        Self(id.into())
    }

    /// The id.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Collects for one run. It travels in the values of the run, so two runs never mix, on whatever thread they work.
#[derive(Clone)]
pub(crate) struct RunRecord(Arc<Mutex<Seen>>);

struct Seen {
    /// `None` after the run. A tool can keep the values of the run for longer, and a span ends only with its last holder.
    span: Option<Span>,
    usage: Option<UsageDetails>,
    has_response_id: bool,
    /// The instructions that the span has, as one text.
    instructions: Option<String>,
}

impl RunRecord {
    /// A record for the run with this span.
    pub(crate) fn new(span: Span) -> Self {
        Self(Arc::new(Mutex::new(Seen {
            span: Some(span),
            usage: None,
            has_response_id: false,
            instructions: None,
        })))
    }

    /// Lets the span go, at the end of the run.
    pub(crate) fn close(&self) {
        let span = self.seen().span.take();
        // Without the lock: a subscriber can work when a span ends.
        drop(span);
    }

    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds what a request to the model brought.
    pub(crate) fn add(&self, response: &ChatResponse) {
        let mut seen = self.seen();
        seen.has_response_id |= response.response_id.is_some();
        if let Some(usage) = response
            .usage_details
            .as_ref()
            .filter(|one| !one.is_empty())
        {
            match &mut seen.usage {
                Some(sum) => *sum += usage,
                sum => *sum = Some(usage.clone()),
            }
        }
    }

    /// The tokens of all requests. `None` when no request told them.
    pub(crate) fn usage(&self) -> Option<UsageDetails> {
        self.seen().usage.clone()
    }

    /// The span of a request has the id of the answer already.
    pub(crate) fn has_response_id(&self) -> bool {
        self.seen().has_response_id
    }

    /// Writes instructions on the span of the run.
    ///
    /// A provider can add instructions after the start of the run, so a request writes them again. It does so only when the span of
    /// the request is directly in the one of the run, and when its instructions begin with the ones that are there: a tool can use
    /// the model for something else.
    pub(crate) fn set_instructions(&self, texts: &[String], parent: Option<&Id>) {
        let mut seen = self.seen();
        let Some(span) = seen.span.clone() else {
            return;
        };
        if texts.is_empty() || parent != span.id().as_ref() {
            return;
        }
        let new = texts.join("\n");
        let continues = seen.instructions.as_ref().is_none_or(|old| {
            let rest = new.strip_prefix(old.as_str());
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('\n'))
        });
        if continues {
            let name = agent_framework_core::telemetry::names::SYSTEM_INSTRUCTIONS;
            let json = crate::content::instructions(texts);
            // Safe in a span: `json` is here only when the switch for private data is on.
            span.record(name, json);
            seen.instructions = Some(new);
        }
    }
}
