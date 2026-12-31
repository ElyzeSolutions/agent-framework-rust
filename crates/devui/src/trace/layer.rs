//! Reads the spans of the program and of the framework.

use std::sync::Arc;

use agent_framework_core::telemetry::SPAN_EVENTS;
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_subscriber::layer::{Context, Layer};
use tracing_subscriber::registry::LookupSpan;

use super::Queue;
use super::span::{Fields, OpenSpan};

/// Gives the spans of each run to its [`Traces`](super::Traces). Spans outside of a run are not kept.
///
/// ```
/// use tracing_subscriber::layer::SubscriberExt;
///
/// let subscriber = tracing_subscriber::registry().with(agent_framework_devui::trace::TraceLayer);
/// # drop(subscriber);
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct TraceLayer;

fn belongs_to_a_span(metadata: &Metadata<'_>) -> bool {
    metadata.target() == SPAN_EVENTS || metadata.fields().field("exception.type").is_some()
}

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for TraceLayer {
    fn on_new_span(&self, attributes: &Attributes<'_>, id: &Id, context: Context<'_, S>) {
        if *attributes.metadata().level() > Level::INFO {
            return;
        }
        let Some(span) = context.span(id) else {
            return;
        };
        // The nearest span around it that is on the list. A span of the level "debug" between them is left out.
        let around = span.scope().skip(1).find_map(|outer| {
            let extensions = outer.extensions();
            if let Some(open) = extensions.get::<OpenSpan>() {
                return Some((Arc::clone(&open.queue), Some(open.id)));
            }
            let queue = extensions.get::<Arc<Queue>>()?;
            Some((Arc::clone(queue), None))
        });
        let Some((queue, parent)) = around else {
            return;
        };
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        let open = OpenSpan::new(queue, parent, attributes.metadata().name(), fields);
        span.extensions_mut().insert(open);
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, context: Context<'_, S>) {
        let span = context.span(id);
        let Some(span) = span else {
            return;
        };
        let mut extensions = span.extensions_mut();
        if let Some(open) = extensions.get_mut::<OpenSpan>() {
            values.record(&mut open.fields);
        }
    }

    fn on_event(&self, event: &Event<'_>, context: Context<'_, S>) {
        if !belongs_to_a_span(event.metadata()) {
            return;
        }
        let Some(span) = context.event_span(event) else {
            return;
        };
        let mut extensions = span.extensions_mut();
        if let Some(open) = extensions.get_mut::<OpenSpan>() {
            let mut fields = Fields::default();
            event.record(&mut fields);
            open.add_event(event.metadata().name(), fields);
        }
    }

    fn on_close(&self, id: Id, context: Context<'_, S>) {
        let open = context
            .span(&id)
            .and_then(|span| span.extensions_mut().remove::<OpenSpan>());
        if let Some(open) = open {
            let queue = Arc::clone(&open.queue);
            queue.push(open.finish());
        }
    }
}
