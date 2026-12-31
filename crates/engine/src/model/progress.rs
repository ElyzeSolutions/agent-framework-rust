//! What the observer learns about the answer that comes now.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use agent_framework_core::types::ChatResponseUpdate;
use agent_framework_core::{BoxFuture, Clock, RunEvent, RunObserver, Verdict};

/// The times and the text of one answer, as far as it came.
pub(crate) struct Progress {
    clock: Arc<dyn Clock>,
    started: Instant,
    last: Instant,
    first_output: Option<Duration>,
    first_text: Option<Duration>,
    longest_silence: Option<Duration>,
    text: String,
}

impl Progress {
    pub(super) fn start(clock: Arc<dyn Clock>) -> Self {
        let started = clock.now();
        Self {
            clock,
            started,
            last: started,
            first_output: None,
            first_text: None,
            longest_silence: None,
            text: String::new(),
        }
    }

    pub(super) fn take(&mut self, update: &ChatResponseUpdate) {
        let now = self.clock.now();
        let since_start = now.saturating_duration_since(self.started);
        if self.first_output.is_none() {
            self.first_output = Some(since_start);
        } else {
            let silence = now.saturating_duration_since(self.last);
            self.longest_silence = self.longest_silence.max(Some(silence));
        }
        self.last = now;
        for text in update.contents.iter().filter_map(|part| part.as_text()) {
            if !text.is_empty() {
                self.first_text.get_or_insert(since_start);
                self.text.push_str(text);
            }
        }
    }

    /// The event for the end of the call.
    pub(super) fn end(&self, index: u32, tries: u32) -> RunEvent {
        let duration = self.clock.now().saturating_duration_since(self.started);
        let mut event = RunEvent::model_call_ended(index, duration);
        if let RunEvent::ModelCallEnded {
            first_output,
            first_text,
            longest_silence,
            attempts,
            ..
        } = &mut event
        {
            *first_output = self.first_output;
            *first_text = self.first_text;
            *longest_silence = self.longest_silence;
            *attempts = tries;
        }
        event
    }

    pub(super) fn into_text(self) -> Option<String> {
        Some(self.text).filter(|text| !text.is_empty())
    }
}

/// The observer for the client of one model call. The client says when it waits for its next try.
pub(super) struct Tries {
    observer: Arc<dyn RunObserver>,
    waits: AtomicU32,
}

impl Tries {
    pub(super) fn new(observer: Arc<dyn RunObserver>) -> Arc<Self> {
        Arc::new(Self {
            observer,
            waits: AtomicU32::new(0),
        })
    }

    /// How many times the request went out.
    pub(super) fn count(&self) -> u32 {
        self.waits.load(Ordering::Relaxed).saturating_add(1)
    }
}

impl RunObserver for Tries {
    fn event<'a>(&'a self, event: &'a RunEvent) -> BoxFuture<'a, Verdict> {
        if matches!(event, RunEvent::Waiting { .. }) {
            self.waits.fetch_add(1, Ordering::Relaxed);
        }
        self.observer.event(event)
    }
}
