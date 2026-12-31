//! What the framework tells: nothing, facts, or also private data.

use std::fmt;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use agent_framework_types::Result;
use tracing::{info, warn};

use super::sink::{Plain, TelemetrySink};
use crate::{SettingValue, Settings, Values};

const INSTRUMENTATION: &str = "ENABLE_INSTRUMENTATION";
const SENSITIVE_DATA: &str = "ENABLE_SENSITIVE_DATA";
const MESSAGE_EVENTS: &str = "ENABLE_MESSAGE_EVENTS";
const OPT_IN: &str = "OTEL_SEMCONV_STABILITY_OPT_IN";
/// The word in the list of [`OPT_IN`] for the latest conventions.
const LATEST: &str = "gen_ai_latest_experimental";

// All switches are in one number, so a reader never sees a half of a change.
const ON: u8 = 1;
const SENSITIVE: u8 = 1 << 1;
const EVENTS: u8 = 1 << 2;
const BASELINE: u8 = 1 << 3;
/// The program switched everything off. This wins over all others.
const DISABLED: u8 = 1 << 4;

/// The version of the conventions of `OpenTelemetry` for generative AI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Conventions {
    /// The newest ones. Messages are attributes of the spans.
    #[default]
    Latest,
    /// Version 1.36. Messages are only events.
    Baseline,
}

/// A list of words with commas. Without the word for the latest conventions it is the baseline, also when it is empty.
impl SettingValue for Conventions {
    fn read(list: &str) -> Option<Self> {
        let is_latest = list.split(',').any(|word| word.trim() == LATEST);
        Some(if is_latest {
            Self::Latest
        } else {
            Self::Baseline
        })
    }
}

/// What [`Telemetry::enable`] changes besides switching the telemetry on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Enable {
    /// Also tell private data: messages, instructions, arguments, results and texts of errors. `None` reads
    /// `ENABLE_SENSITIVE_DATA` again.
    pub sensitive: Option<bool>,
    /// Send each message as an event too. `None` changes nothing.
    pub message_events: Option<bool>,
    /// Do it also after [`Telemetry::disable`].
    pub force: bool,
}

impl Enable {
    /// Also tells private data. Use it only where the store of the telemetry may hold such data.
    #[must_use]
    pub const fn sensitive() -> Self {
        Self {
            sensitive: Some(true),
            message_events: None,
            force: false,
        }
    }

    /// Does it also after [`Telemetry::disable`].
    #[must_use]
    pub const fn force(mut self) -> Self {
        self.force = true;
        self
    }
}

/// The switches of the telemetry. A clone is the same switches.
///
/// Without a change by the program or the environment, the framework tells facts, for example names, times and numbers of tokens,
/// and no private data. The variables are the ones of Python: `ENABLE_INSTRUMENTATION`, `ENABLE_SENSITIVE_DATA`,
/// `ENABLE_MESSAGE_EVENTS` and `OTEL_SEMCONV_STABILITY_OPT_IN`.
///
/// Most programs use only [`Telemetry::process`]. A run can have its own switches: put them into its [`Values`].
#[derive(Clone)]
pub struct Telemetry(Arc<Inner>);

struct Inner {
    switches: AtomicU8,
    settings: Settings,
    sink: RwLock<Arc<dyn TelemetrySink>>,
}

impl Telemetry {
    /// The switches of the process. The first call reads the environment.
    ///
    /// A value that is no switch means "off", and a warning names its variable.
    pub fn process() -> &'static Self {
        static PROCESS: OnceLock<Telemetry> = OnceLock::new();
        PROCESS.get_or_init(|| {
            let settings = Settings::default();
            let switches = read_switches(&settings, |name| {
                settings.get(name, None).unwrap_or_else(|_| {
                    warn!("The variable {name} is not a switch, so it counts as off.");
                    Some(false)
                })
            });
            Self::from_parts(switches, settings)
        })
    }

    /// Switches of their own from these settings.
    ///
    /// # Errors
    ///
    /// A setting has a value that is no switch.
    pub fn new(settings: &Settings) -> Result<Self> {
        for name in [INSTRUMENTATION, SENSITIVE_DATA, MESSAGE_EVENTS] {
            settings.get::<bool>(name, None)?;
        }
        let switches = read_switches(settings, |name| settings.get(name, None).ok().flatten());
        Ok(Self::from_parts(switches, settings.clone()))
    }

    fn from_parts(switches: u8, settings: Settings) -> Self {
        if switches & SENSITIVE != 0 && switches & ON == 0 {
            warn!("Telemetry of private data is on, but the telemetry is off. Nothing is told.");
        }
        Self(Arc::new(Inner {
            switches: AtomicU8::new(switches),
            settings,
            sink: RwLock::new(Arc::new(Plain)),
        }))
    }

    /// The switches of a run: its own ones, or the ones of the process.
    #[must_use]
    pub fn of(values: &Values) -> &Self {
        match values.get::<Self>() {
            Some(own) => own,
            None => Self::process(),
        }
    }

    /// The framework tells what it does.
    #[must_use]
    pub fn is_on(&self) -> bool {
        self.has(ON)
    }

    /// The framework also tells private data. False when the telemetry is off.
    #[must_use]
    pub fn is_sensitive(&self) -> bool {
        self.has(ON | SENSITIVE)
    }

    /// Each message is also an event. It is private data, so nothing is sent without [`is_sensitive`](Self::is_sensitive).
    #[must_use]
    pub fn sends_message_events(&self) -> bool {
        self.load() & EVENTS != 0
    }

    /// The version of the conventions.
    #[must_use]
    pub fn conventions(&self) -> Conventions {
        if self.load() & BASELINE == 0 {
            Conventions::Latest
        } else {
            Conventions::Baseline
        }
    }

    /// Messages, arguments and results are attributes of the spans. The baseline has no such attributes.
    #[must_use]
    pub fn shows_content(&self) -> bool {
        self.is_sensitive() && self.conventions() == Conventions::Latest
    }

    /// The program called [`disable`](Self::disable), and nothing took it back. A part that would set up exporters must not do it then.
    #[must_use]
    pub fn is_disabled(&self) -> bool {
        self.load() & DISABLED != 0
    }

    /// Switches the telemetry on. After [`disable`](Self::disable) it does nothing without [`Enable::force`].
    pub fn enable(&self, enable: Enable) {
        let sensitive = enable.sensitive.unwrap_or_else(|| {
            let again = self.0.settings.get::<bool>(SENSITIVE_DATA, None);
            again.ok().flatten().unwrap_or(false)
        });
        let next = |now: u8| {
            if now & DISABLED != 0 && !enable.force {
                return None;
            }
            let mut next = put(now & !DISABLED | ON, SENSITIVE, sensitive);
            if let Some(events) = enable.message_events {
                next = put(next, EVENTS, events);
            }
            Some(next)
        };
        let changed = self
            .0
            .switches
            .try_update(Ordering::AcqRel, Ordering::Acquire, next);
        if changed.is_err() {
            info!(
                "The program disabled the telemetry, so it stays off. `Enable::force` switches it on."
            );
        }
    }

    /// Switches everything off, and it stays off until somebody uses [`Enable::force`]. Spans that are open end as usual.
    pub fn disable(&self) {
        let off = |now: u8| now & !(ON | SENSITIVE) | DISABLED;
        self.0
            .switches
            .update(Ordering::AcqRel, Ordering::Acquire, off);
    }

    /// Where the switches come from. A part that sets up exporters reads its own settings in the same places.
    #[must_use]
    pub fn settings(&self) -> &Settings {
        &self.0.settings
    }

    /// Sends measurements and events here from now on.
    pub fn set_sink(&self, sink: Arc<dyn TelemetrySink>) {
        *self.0.sink.write().unwrap_or_else(PoisonError::into_inner) = sink;
    }

    /// Where measurements and events go.
    #[must_use]
    pub fn sink(&self) -> Arc<dyn TelemetrySink> {
        let sink = self.0.sink.read().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(&sink)
    }

    fn load(&self) -> u8 {
        self.0.switches.load(Ordering::Acquire)
    }

    fn has(&self, wanted: u8) -> bool {
        self.load() & (wanted | DISABLED) == wanted
    }
}

/// Reads all switches. `read` gives the value of a variable.
fn read_switches(settings: &Settings, read: impl Fn(&str) -> Option<bool>) -> u8 {
    let conventions = settings.get(OPT_IN, None).ok().flatten();
    let is_baseline = conventions == Some(Conventions::Baseline);
    let switches = put(0, ON, read(INSTRUMENTATION).unwrap_or(true));
    let switches = put(switches, SENSITIVE, read(SENSITIVE_DATA).unwrap_or(false));
    let switches = put(switches, EVENTS, read(MESSAGE_EVENTS).unwrap_or(true));
    put(switches, BASELINE, is_baseline)
}

const fn put(switches: u8, which: u8, on: bool) -> u8 {
    if on {
        switches | which
    } else {
        switches & !which
    }
}

impl fmt::Debug for Telemetry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Telemetry")
            .field("on", &self.is_on())
            .field("sensitive", &self.is_sensitive())
            .field("message_events", &self.sends_message_events())
            .field("conventions", &self.conventions())
            .field("disabled", &self.is_disabled())
            .finish_non_exhaustive()
    }
}
