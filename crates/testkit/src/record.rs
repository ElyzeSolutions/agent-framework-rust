//! Reads the telemetry of the code under test: spans, log lines, measurements and messages.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Debug;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use agent_framework_core::telemetry::{
    Amount, AttributeValue, MessageEvent, Metric, MetricAttributes, Telemetry, TelemetrySink,
    TraceContext,
};
use agent_framework_core::types::Result;
use agent_framework_core::{Environment, Settings};
use serde_json::Value;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::DefaultGuard;
use tracing::{Dispatch, Event, Level, Metadata, Span, Subscriber};
use tracing_subscriber::Registry;
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};
use tracing_subscriber::registry::LookupSpan;

type Fields = BTreeMap<String, Value>;

/// One span.
#[derive(Debug, Clone, Default)]
pub struct SpanRecord {
    place: usize,
    parent: Option<usize>,
    /// The name for `OpenTelemetry`, or the one in the code.
    pub name: String,
    /// The values that somebody wrote.
    pub fields: Fields,
    /// Nobody can write more into it.
    pub is_closed: bool,
    /// Its place in the order in which the spans ended.
    pub end: Option<usize>,
    /// The earlier spans that it points to, also spans of another process.
    pub links: Vec<TraceContext>,
}

impl SpanRecord {
    /// A value as a text. A number is written as in JSON.
    #[must_use]
    pub fn get(&self, field: &str) -> Option<String> {
        self.fields.get(field).map(|value| {
            let text = value.as_str().map(str::to_owned);
            text.unwrap_or_else(|| value.to_string())
        })
    }

    /// The value of a field with JSON inside.
    #[must_use]
    pub fn json(&self, field: &str) -> Option<Value> {
        serde_json::from_str(self.fields.get(field)?.as_str()?).ok()
    }

    /// The span says that its work failed.
    #[must_use]
    pub fn is_error(&self) -> bool {
        self.get("otel.status_code").as_deref() == Some("ERROR")
    }

    /// It is directly in the other span.
    #[must_use]
    pub fn is_in(&self, parent: &Self) -> bool {
        self.parent == Some(parent.place)
    }

    /// Where the span is. All spans of a recorder are in one trace.
    #[must_use]
    pub fn trace_context(&self) -> TraceContext {
        place_in_trace(self.place)
    }

    /// It points to the other span.
    #[must_use]
    pub fn is_linked_to(&self, earlier: &Self) -> bool {
        self.links.contains(&earlier.trace_context())
    }

    /// No span is around it.
    #[must_use]
    pub const fn is_first(&self) -> bool {
        self.parent.is_none()
    }
}

fn place_in_trace(place: usize) -> TraceContext {
    let number = u64::try_from(place).unwrap_or(u64::MAX);
    TraceContext::new(1, number.saturating_add(1), true)
}

/// One log line.
#[derive(Debug, Clone)]
pub struct Line {
    /// How important it is.
    pub level: Level,
    /// The part of the code that wrote it.
    pub target: String,
    /// The text.
    pub message: String,
    /// The other values.
    pub fields: Fields,
    span: Option<usize>,
}

impl Line {
    /// It was written in this span.
    #[must_use]
    pub fn is_in(&self, span: &SpanRecord) -> bool {
        self.span == Some(span.place)
    }
}

/// One measured value.
#[derive(Debug, Clone)]
pub struct Measured {
    /// The name of the measurement.
    pub name: &'static str,
    /// The value.
    pub amount: Amount,
    /// The attributes.
    pub attributes: BTreeMap<&'static str, AttributeValue>,
    span: Option<usize>,
}

impl Measured {
    /// An attribute that is a text.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        match self.attributes.get(name)? {
            AttributeValue::Text(text) => Some(text),
            AttributeValue::Number(_) | AttributeValue::Flag(_) => None,
        }
    }

    /// The names of the attributes.
    #[must_use]
    pub fn names(&self) -> Vec<&'static str> {
        self.attributes.keys().copied().collect()
    }

    /// It was measured in this span.
    #[must_use]
    pub fn is_in(&self, span: &SpanRecord) -> bool {
        self.span == Some(span.place)
    }
}

#[derive(Default)]
struct Notes {
    spans: Vec<SpanRecord>,
    /// The place of each open span. The registry uses the number of a closed span again.
    open: HashMap<u64, usize>,
    ended: usize,
    lines: Vec<Line>,
    measured: Vec<Measured>,
    messages: Vec<(MessageEvent, Option<usize>)>,
}

/// What the code under test told. A clone reads the same.
#[derive(Clone, Default)]
pub struct Recorder {
    notes: Arc<Mutex<Notes>>,
    hides_spans: bool,
}

/// A recorder that reads this thread until it is dropped.
pub struct Recording {
    recorder: Recorder,
    dispatch: Dispatch,
    _guard: DefaultGuard,
}

impl Recording {
    /// The same reader for another thread, see `tracing::dispatcher::with_default`.
    #[must_use]
    pub const fn dispatch(&self) -> &Dispatch {
        &self.dispatch
    }
}

impl std::ops::Deref for Recording {
    type Target = Recorder;

    fn deref(&self) -> &Recorder {
        &self.recorder
    }
}

impl Recorder {
    /// Reads all of this thread. A test with the default runtime of Tokio does all its work on one thread.
    #[must_use]
    pub fn start() -> Recording {
        Self::default().listen()
    }

    /// The same, but nobody wants the spans, as with a sampler that drops them.
    #[must_use]
    pub fn start_without_spans() -> Recording {
        let recorder = Self {
            hides_spans: true,
            ..Self::default()
        };
        recorder.listen()
    }

    fn listen(self) -> Recording {
        // With only one subscriber, `tracing` asks the thread that logs a line for the first time if somebody wants it. When that
        // thread is another test, without a subscriber, the line is off for this test too.
        static OTHER: OnceLock<Dispatch> = OnceLock::new();
        OTHER.get_or_init(|| Dispatch::new(Registry::default().with(Self::default())));
        let dispatch = Dispatch::new(Registry::default().with(self.clone()));
        Recording {
            recorder: self,
            _guard: tracing::dispatcher::set_default(&dispatch),
            dispatch,
        }
    }

    /// Switches from these variables. What they measure and send comes to this recorder.
    ///
    /// # Errors
    ///
    /// A variable has a value that is no switch.
    pub fn telemetry(&self, variables: &[(&str, &str)]) -> Result<Telemetry> {
        let variables = variables.iter();
        let environment = variables.fold(Environment::empty(), |all, (name, value)| {
            all.with(*name, *value)
        });
        let telemetry = Telemetry::new(&Settings::new("").with_environment(environment))?;
        telemetry.set_sink(Arc::new(self.clone()));
        Ok(telemetry)
    }

    /// All spans in the order in which they started.
    #[must_use]
    pub fn spans(&self) -> Vec<SpanRecord> {
        self.notes().spans.clone()
    }

    /// The names of all spans in the order in which they started.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        let notes = self.notes();
        notes.spans.iter().map(|span| span.name.clone()).collect()
    }

    /// The only span with this start of its name.
    ///
    /// # Panics
    ///
    /// There is none, or more than one.
    #[must_use]
    #[track_caller]
    pub fn span(&self, name: &str) -> SpanRecord {
        let mut spans = self.spans();
        let names = self.names();
        spans.retain(|span| span.name.starts_with(name));
        assert_eq!(spans.len(), 1, "one span '{name}' in {names:?}");
        spans.remove(0)
    }

    /// All log lines.
    #[must_use]
    pub fn lines(&self) -> Vec<Line> {
        self.notes().lines.clone()
    }

    /// The texts of the log lines with this level.
    #[must_use]
    pub fn texts(&self, level: Level) -> Vec<String> {
        let notes = self.notes();
        let lines = notes.lines.iter().filter(|line| line.level == level);
        lines.map(|line| line.message.clone()).collect()
    }

    /// The values that were measured under this name.
    #[must_use]
    pub fn measured(&self, metric: &Metric) -> Vec<Measured> {
        let mut measured = self.notes().measured.clone();
        measured.retain(|one| one.name == metric.name);
        measured
    }

    /// The messages that came as events.
    #[must_use]
    pub fn messages(&self) -> Vec<MessageEvent> {
        let notes = self.notes();
        notes.messages.iter().map(|(one, _)| one.clone()).collect()
    }

    /// The messages that were sent in this span.
    #[must_use]
    pub fn messages_in(&self, span: &SpanRecord) -> Vec<MessageEvent> {
        let notes = self.notes();
        let messages = notes.messages.iter();
        let messages = messages.filter(|(_, place)| *place == Some(span.place));
        messages.map(|(one, _)| one.clone()).collect()
    }

    /// Everything as one text, to look for a secret.
    #[must_use]
    pub fn everything(&self) -> String {
        let notes = self.notes();
        let Notes {
            spans,
            lines,
            measured,
            messages,
            ..
        } = &*notes;
        format!("{spans:?} {lines:?} {measured:?} {messages:?}")
    }

    /// Forgets everything so far.
    pub fn clear(&self) {
        *self.notes() = Notes::default();
    }

    fn notes(&self) -> MutexGuard<'_, Notes> {
        self.notes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Which of the spans has this number now.
    fn place(&self, id: &Id) -> Option<usize> {
        self.notes().open.get(&id.into_u64()).copied()
    }

    /// The span in which this thread works.
    fn current(&self) -> Option<usize> {
        self.place(&Span::current().id()?)
    }

    fn change(&self, id: &Id, change: impl FnOnce(&mut SpanRecord)) {
        let mut notes = self.notes();
        let place = notes.open.get(&id.into_u64()).copied();
        if let Some(span) = place.and_then(|place| notes.spans.get_mut(place)) {
            change(span);
        }
    }
}

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for Recorder {
    fn enabled(&self, metadata: &Metadata<'_>, _context: Context<'_, S>) -> bool {
        metadata.is_event() || !self.hides_spans
    }

    fn on_new_span(&self, attributes: &Attributes<'_>, id: &Id, context: Context<'_, S>) {
        let mut fields = Fields::new();
        attributes.record(&mut Reader(&mut fields));
        let parent = context.span(id).and_then(|span| span.parent());
        let name = fields.remove("otel.name");
        let name = name.as_ref().and_then(Value::as_str);
        let parent = parent.and_then(|parent| self.place(&parent.id()));
        let mut notes = self.notes();
        let place = notes.spans.len();
        notes.open.insert(id.into_u64(), place);
        notes.spans.push(SpanRecord {
            place,
            parent,
            name: name.unwrap_or(attributes.metadata().name()).to_owned(),
            fields,
            ..SpanRecord::default()
        });
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, _context: Context<'_, S>) {
        self.change(id, |span| {
            values.record(&mut Reader(&mut span.fields));
            if let Some(Value::String(name)) = span.fields.remove("otel.name") {
                span.name = name;
            }
        });
    }

    fn on_event(&self, event: &Event<'_>, context: Context<'_, S>) {
        let mut fields = Fields::new();
        event.record(&mut Reader(&mut fields));
        let message = fields.remove("message");
        let line = Line {
            level: *event.metadata().level(),
            target: event.metadata().target().to_owned(),
            message: message
                .and_then(|text| text.as_str().map(str::to_owned))
                .unwrap_or_default(),
            fields,
            span: context
                .event_span(event)
                .and_then(|span| self.place(&span.id())),
        };
        self.notes().lines.push(line);
    }

    fn on_close(&self, id: Id, _context: Context<'_, S>) {
        let mut notes = self.notes();
        notes.ended += 1;
        let end = notes.ended;
        drop(notes);
        self.change(&id, |span| {
            span.is_closed = true;
            span.end = Some(end);
        });
        self.notes().open.remove(&id.into_u64());
    }
}

impl TelemetrySink for Recorder {
    fn measure(&self, metric: &Metric, amount: Amount, attributes: &MetricAttributes) {
        let measured = Measured {
            name: metric.name,
            amount,
            attributes: attributes.iter().cloned().collect(),
            span: self.current(),
        };
        self.notes().measured.push(measured);
    }

    fn send(&self, event: MessageEvent) {
        let span = self.current();
        self.notes().messages.push((event, span));
    }

    fn trace_context(&self, span: &Span) -> Option<TraceContext> {
        self.place(&span.id()?).map(place_in_trace)
    }

    fn link(&self, span: &Span, earlier: &TraceContext) {
        if let Some(id) = span.id()
            && earlier.ids().is_some()
        {
            self.change(&id, |span| span.links.push(earlier.clone()));
        }
    }
}

struct Reader<'a>(&'a mut Fields);

impl Reader<'_> {
    fn put(&mut self, field: &Field, value: impl Into<Value>) {
        self.0.insert(field.name().to_owned(), value.into());
    }
}

impl Visit for Reader<'_> {
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.put(field, value);
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.put(field, value);
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.put(field, value);
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.put(field, value);
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.put(field, value);
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.put(field, format!("{value:?}"));
    }
}
