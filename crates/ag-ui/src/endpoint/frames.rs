//! Events as the bytes of an answer.

use std::fmt;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{Error, JsonMap};
use bytes::Bytes;
use futures_util::Stream;
use tokio::sync::mpsc;
use tokio::time::{Instant, Sleep, sleep};

use crate::protocol::{Event, EventKind};
use crate::run::EventStream;

/// The body of the answer: one piece for each event.
///
/// A program that drops it stops the run, but for a detached one.
#[must_use = "nothing runs until somebody reads"]
pub struct Frames {
    source: Source,
    keepalive: Option<Keepalive>,
}

enum Source {
    /// A text that is ready.
    Whole(Option<Bytes>),
    Direct(Box<Encoder>),
    Detached {
        frames: mpsc::Receiver<Bytes>,
        /// Tells the run that somebody reads.
        is_read: Arc<AtomicBool>,
    },
}

struct Keepalive {
    every: Duration,
    sleep: Pin<Box<Sleep>>,
}

impl fmt::Debug for Frames {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frames")
            .field("is_whole", &matches!(self.source, Source::Whole(_)))
            .finish_non_exhaustive()
    }
}

impl Frames {
    const fn new(source: Source) -> Self {
        Self {
            source,
            keepalive: None,
        }
    }

    pub(super) fn whole(text: String) -> Self {
        Self::new(Source::Whole(Some(text.into())))
    }

    pub(super) fn direct(events: EventStream) -> Self {
        Self::new(Source::Direct(Box::new(Encoder::new(events))))
    }

    pub(super) const fn detached(frames: mpsc::Receiver<Bytes>, is_read: Arc<AtomicBool>) -> Self {
        Self::new(Source::Detached { frames, is_read })
    }

    pub(super) fn keepalive(mut self, every: Option<Duration>) -> Self {
        self.keepalive = every.map(|every| Keepalive {
            every,
            sleep: Box::pin(sleep(every)),
        });
        self
    }
}

impl Stream for Frames {
    type Item = Bytes;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Bytes>> {
        let this = &mut *self;
        let next = match &mut this.source {
            Source::Whole(text) => return Poll::Ready(text.take()),
            Source::Direct(encoder) => encoder
                .poll_next(cx)
                .map(|frame| frame.map(|frame| frame.bytes)),
            Source::Detached { frames, is_read } => {
                is_read.store(true, Ordering::Relaxed);
                frames.poll_recv(cx)
            }
        };
        let Some(keepalive) = &mut this.keepalive else {
            return next;
        };
        if next.is_pending() {
            ready!(keepalive.sleep.as_mut().poll(cx));
        }
        let later = Instant::now().checked_add(keepalive.every);
        if let Some(later) = later {
            keepalive.sleep.as_mut().reset(later);
        }
        match next {
            Poll::Ready(frame) => Poll::Ready(frame),
            Poll::Pending => Poll::Ready(Some(Bytes::from_static(b": keepalive\n\n"))),
        }
    }
}

pub(super) struct Frame {
    pub bytes: Bytes,
    /// The run is over with it.
    pub is_last: bool,
}

/// Writes events. A failure of the run is the last event.
pub(super) struct Encoder(Option<EventStream>);

impl Encoder {
    pub(super) const fn new(events: EventStream) -> Self {
        Self(Some(events))
    }

    pub(super) fn poll_next(&mut self, cx: &mut Context<'_>) -> Poll<Option<Frame>> {
        let Some(events) = &mut self.0 else {
            return Poll::Ready(None);
        };
        let next = ready!(Pin::new(events).poll_next(cx));
        Poll::Ready(match next {
            Some(Ok(event)) => Some(frame(&event)),
            Some(Err(error)) => {
                self.0 = None;
                tracing::error!(error = %log_text(&error), "an AG-UI run failed");
                Some(frame(&failure(&error)))
            }
            None => {
                self.0 = None;
                None
            }
        })
    }
}

fn frame(event: &Event) -> Frame {
    let is_last = matches!(
        event.kind,
        EventKind::RunFinished { .. } | EventKind::RunError { .. }
    );
    let json = serde_json::Value::Object(event.to_json());
    Frame {
        bytes: format!("data: {json}\n\n").into(),
        is_last,
    }
}

/// The caller gets no detail: it can name parts of the server.
fn failure(error: &Error) -> Event {
    Event {
        kind: EventKind::RunError {
            message: "An internal error has occurred while streaming events.".to_owned(),
            code: Some(format!("{:?}", error.kind())),
        },
        extra: JsonMap::new(),
    }
}
