//! An agent whose conversations are in entities of the scheduler.
//!
//! One entity has one conversation. It does one turn at a time and saves its state once, at the end of the turn. The request has a
//! name, the correlation id. A second request with the same name gets the first answer, and the agent does not run again.

mod cleanup;
mod commit;
mod end;
mod failure;
mod guard;
mod maintenance;
mod notes;
mod old;
mod run;
mod same;
mod session;
mod turn;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{Agent, BoxFuture, Clock, SystemClock, keys, share};
use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::invalid;
use crate::journal::Journal;
use crate::live::{LiveChannel, TurnListener};
use crate::names::AddressVersion;
use crate::retention::{Retention, SCHEDULER_STATE_LIMIT, StateBudget};
use crate::state::ProofLimit;
use crate::state::SessionState;
use crate::worker::{EntityCall, EntityHandler, EntityReply, Fault, StateWrite, Tasks};
use notes::OpenNotes;
use old::OldSessions;
pub use old::{FindProof, OldProof};

pub(crate) use failure::STOPPED;

/// The names of the operations. Case does not count, because .NET writes them in another way.
/// The operation for one turn.
pub(crate) const RUN: &str = "run";
const RESET: &str = "reset";
const EXPIRE: &str = "expire_responses";
const DELETE: &str = "delete";
const MIGRATE: &str = "migrate";
/// The name of .NET, so that each program understands a signal of the other one.
const CHECK_END: &str = "CheckAndDeleteIfExpired";

/// After an error of the store of the notes.
const PAUSE: Duration = Duration::from_secs(1);

/// The operation that removes the last trace of a deleted conversation. An entity sends it to itself.
const FORGET_DELETION: &str = "forget_deletion";

/// How an agent gets the older messages of its conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum HistoryMode {
    /// The agent keeps its messages in the session, under this key. An agent of this framework does so, usually with the key
    /// [`keys::HISTORY`]. An agent with an own place for its messages, or whose service keeps them, takes nothing from the session,
    /// and then the entity keeps no messages either.
    Session(String),
    /// The agent has no memory. It gets the whole conversation as its input in each turn.
    Replay,
}

impl Default for HistoryMode {
    fn default() -> Self {
        Self::Session(keys::HISTORY.to_owned())
    }
}

/// An agent whose conversations are in entities.
///
/// ```
/// use std::sync::Arc;
///
/// use agent_framework_core::Agent;
/// use agent_framework_durable::{DurableAgent, FileJournal, Journal, Tasks};
///
/// # fn example(agent: Arc<dyn Agent>) -> Result<(), Box<dyn std::error::Error>> {
/// let mut tasks = Tasks::new();
/// let journal = Journal::new(Arc::new(FileJournal::new("/var/lib/my-app/journal")?));
/// DurableAgent::new(agent)?.with_journal(journal).register(&mut tasks)?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct DurableAgent(Arc<Settings>);

#[derive(Clone)]
struct Settings {
    agent: Arc<dyn Agent>,
    name: String,
    version: AddressVersion,
    /// Set when this worker also takes the conversations of the old generation.
    old_sessions: Option<OldSessions>,
    history: HistoryMode,
    retention: Retention,
    state_limit: u64,
    /// How long an answer can be read after its turn.
    window: Duration,
    proofs: ProofLimit,
    /// How long a conversation stays without a new turn.
    time_to_live: Option<Duration>,
    /// Not more often than this, the entity looks at its end.
    check_pause: Duration,
    /// The entity looks at the end of each answer, and not only at the next turn.
    cleans_results: bool,
    telemetry: Option<Telemetry>,
    journal: Option<Journal>,
    notes: OpenNotes,
    listener: Option<Arc<dyn TurnListener>>,
    live: Option<Arc<dyn LiveChannel>>,
    clock: Arc<dyn Clock>,
}

impl DurableAgent {
    /// An agent under its own name.
    ///
    /// Its conversations stay until somebody deletes them, see [`with_time_to_live`](Self::with_time_to_live). Without a journal, a
    /// turn that a worker did not finish starts from the beginning, see [`with_journal`](Self::with_journal).
    ///
    /// # Errors
    ///
    /// The agent has no name, or it remembers something itself, see [`named`](Self::named).
    pub fn new(agent: impl Agent + 'static) -> Result<Self> {
        let name = agent.info().name.as_deref().unwrap_or_default().to_owned();
        Self::named(name, agent)
    }

    /// An agent under this name. The name must stay the same, because the scheduler finds the conversations with it.
    ///
    /// # Errors
    ///
    /// The name is blank, or the agent remembers something itself, see [`Agent::state_ids`]: all its conversations would share it, and a
    /// restart would lose it.
    pub fn named(name: impl Into<String>, agent: impl Agent + 'static) -> Result<Self> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(invalid("A durable agent needs a name."));
        }
        if agent.keeps_state() {
            return Err(invalid(
                "This agent, or an agent behind one of its tools, keeps the state of its conversation itself. All durable conversations \
                 would share it.",
            ));
        }
        Ok(Self(Arc::new(Settings {
            agent: share(agent, |it| it),
            name,
            version: AddressVersion::default(),
            old_sessions: None,
            history: HistoryMode::default(),
            retention: Retention::new().with_budget(StateBudget::BackendLimit),
            state_limit: SCHEDULER_STATE_LIMIT,
            window: Duration::from_mins(1),
            proofs: ProofLimit::default(),
            time_to_live: None,
            check_pause: Duration::from_mins(5),
            cleans_results: false,
            telemetry: None,
            journal: None,
            notes: OpenNotes::default(),
            listener: None,
            live: None,
            clock: Arc::new(SystemClock),
        })))
    }

    fn with(mut self, change: impl FnOnce(&mut Settings)) -> Self {
        change(Arc::make_mut(&mut self.0));
        self
    }

    /// Sets the generation of the address.
    #[must_use]
    pub fn with_version(self, version: AddressVersion) -> Self {
        self.with(|settings| settings.version = version)
    }

    /// Goes on with the conversations of an old program, at their own addresses and without a proof about their turns: a late retry of
    /// an old request runs again. The next turn saves a conversation in the new version, and the old program cannot read it any more.
    ///
    /// Turn this on after the last worker of the old program stopped, never before. It needs [`AddressVersion::V2`]: new
    /// conversations have the new address, and this worker also takes the old one.
    ///
    /// Inside a workflow it does not count. An old run has old addresses only: register the workflow a second time with
    /// [`AddressVersion::V1`] for it.
    #[must_use]
    pub fn with_old_sessions(self) -> Self {
        self.with(|settings| settings.old_sessions = Some(OldSessions::default()))
    }

    /// The agent as a part of a workflow. The workflow says its address, and an old run calls it only at the old one.
    pub(crate) fn inside_workflow(self, version: AddressVersion) -> Self {
        self.with(|settings| {
            settings.version = version;
            settings.old_sessions = None;
        })
    }

    /// The same as [`with_old_sessions`](Self::with_old_sessions), with what the old deployment knows about each conversation.
    #[must_use]
    pub fn with_old_proofs(
        self,
        find: impl Fn(&JsonMap, &str) -> Result<OldProof> + Send + Sync + 'static,
    ) -> Self {
        self.with(|settings| settings.old_sessions = Some(OldSessions(Some(Arc::new(find)))))
    }

    /// Sets how the agent gets the older messages.
    #[must_use]
    pub fn with_history(self, history: HistoryMode) -> Self {
        self.with(|settings| settings.history = history)
    }

    /// Sets the rules for the size of the state.
    ///
    /// Without this call the oldest messages go when the state comes near to the limit of the scheduler, because a state above it
    /// cannot be saved. Rules of your own have only the budget that you give them: with [`StateBudget::Off`], a conversation that is
    /// too large takes no more turns.
    #[must_use]
    pub fn with_retention(self, retention: Retention) -> Self {
        self.with(|settings| settings.retention = retention)
    }

    /// Sets the largest state that the scheduler takes, in bytes. Default: [`SCHEDULER_STATE_LIMIT`].
    #[must_use]
    pub fn with_state_limit(self, bytes: u64) -> Self {
        self.with(|settings| settings.state_limit = bytes)
    }

    /// Sets how long an answer can be read after its turn. Default: 60 seconds. The proof that the turn finished stays longer.
    #[must_use]
    pub fn with_delivery_window(self, window: Duration) -> Self {
        self.with(|settings| settings.window = window)
    }

    /// Sets how long the agent remembers that a turn finished. Default: 30 days, and 1,000 turns.
    #[must_use]
    pub fn with_proof_limit(self, limit: ProofLimit) -> Self {
        self.with(|settings| settings.proofs = limit)
    }

    /// Removes each answer when its time is over. Without it the answer goes with the next turn, as in Python, and in a conversation
    /// that ended it stays in the state. .NET always removes it.
    ///
    /// The entity sends one signal to itself for it. The conversation and the proof of the turn stay.
    #[must_use]
    pub fn with_result_cleanup(self, is_on: bool) -> Self {
        self.with(|settings| settings.cleans_results = is_on)
    }

    /// Deletes a conversation that had no turn for this time. Without it a conversation stays for ever, as in Python. .NET takes 14
    /// days when nobody sets a time.
    ///
    /// Take a longer time than the one that a person has for a [decision](crate::orchestration::Decisions).
    ///
    /// With the conversation, the proof goes away that its turns finished. A request that comes again after that runs again.
    #[must_use]
    pub fn with_time_to_live(self, time: Duration) -> Self {
        self.with(|settings| settings.time_to_live = Some(time))
    }

    /// Sets how often an entity may look at the end of its conversation. Default: at most each 5 minutes.
    #[must_use]
    pub fn with_check_pause(self, pause: Duration) -> Self {
        self.with(|settings| settings.check_pause = pause)
    }

    /// Keeps notes about a running turn. After a stop of the worker the next one goes on from the notes: no finished tool runs again,
    /// and a tool that was running gives the result "unknown".
    ///
    /// All workers of the agent need the same store. Without a journal the whole turn starts again, with each of its tools.
    #[must_use]
    pub fn with_journal(self, journal: Journal) -> Self {
        self.with(|settings| settings.journal = Some(journal))
    }

    /// Sends the parts of each answer to this listener.
    #[must_use]
    pub fn with_listener(self, listener: Arc<dyn TurnListener>) -> Self {
        self.with(|settings| settings.listener = Some(listener))
    }

    /// Sends the parts of each answer to this channel, for readers in other programs, and stops a turn when one of them asks for it.
    /// The clients need the same channel, see [`DurableClient::with_live`](crate::DurableClient::with_live).
    #[must_use]
    pub fn with_live(self, channel: Arc<dyn LiveChannel>) -> Self {
        self.with(|settings| settings.live = Some(channel))
    }

    /// Measures with these switches and this sink, and not with the ones of the process. It counts for what the entity does to its
    /// state. The agent has its own.
    #[must_use]
    pub fn with_telemetry(self, telemetry: Telemetry) -> Self {
        self.with(|settings| settings.telemetry = Some(telemetry))
    }

    /// Uses this clock.
    #[must_use]
    pub fn with_clock(self, clock: Arc<dyn Clock>) -> Self {
        self.with(|settings| settings.clock = clock)
    }

    /// The name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.0.name
    }

    /// Gives the agent to a worker.
    ///
    /// # Errors
    ///
    /// A setting is not valid, or the worker has an agent with this name.
    pub fn register(self, tasks: &mut Tasks) -> Result<()> {
        self.0.check()?;
        let name = self.0.version.name(&self.0.name)?;
        if self.0.journal.is_none() {
            tracing::warn!(
                agent = self.0.name,
                "a durable agent has no journal: a turn that a worker does not finish runs again with all its tools"
            );
        }
        if self.0.old_sessions.is_some() {
            let old = AddressVersion::V1.name(&self.0.name)?;
            // Else a refused agent keeps the old name, and the old sessions of another one come to it.
            tasks.check_entity(&name)?;
            tasks.entity(&old, self.clone())?;
        }
        tasks.entity(&name, self)
    }
}

impl Settings {
    fn telemetry(&self) -> &Telemetry {
        let own = self.telemetry.as_ref();
        own.unwrap_or_else(|| Telemetry::process())
    }

    fn check(&self) -> Result<()> {
        self.retention.check()?;
        self.proofs.check()?;
        let is_second = self.version == AddressVersion::V2;
        if self.old_sessions.is_some() && !is_second {
            return Err(invalid(
                "Old sessions need the second generation of the address, so that new conversations do not get an old address.",
            ));
        }
        // `dafx-v2-<name>` of the first generation would be the same entity as `<name>` of the second one.
        let start = self.name.get(..3).unwrap_or_default();
        if is_second && start.eq_ignore_ascii_case("v2-") {
            return Err(invalid(
                "The name of the agent is in the namespace of the second generation of addresses.",
            ));
        }
        if self.window.as_secs() == 0 {
            return Err(invalid(
                "response_delivery_window_seconds must be a positive integer.",
            ));
        }
        if self.time_to_live.is_some_and(|time| time.is_zero()) {
            return Err(invalid("The time to live must be longer than zero."));
        }
        Ok(())
    }

    fn now(&self) -> DateTime<Utc> {
        self.clock.wall().into()
    }

    async fn call(&self, call: EntityCall) -> Result<EntityReply, Fault> {
        let is = |name: &str| call.operation.eq_ignore_ascii_case(name);
        if is(RUN) {
            self.turn(call).await
        } else if is(RESET) {
            Ok(self.reset(&call)?)
        } else if is(EXPIRE) {
            Ok(self.expire(&call)?)
        } else if is(cleanup::CHECK) {
            Ok(self.check_results(&call)?)
        } else if is(DELETE) {
            Ok(self.delete(&call)?)
        } else if is(MIGRATE) {
            Ok(self.migrate(&call)?)
        } else if is(CHECK_END) {
            Ok(self.check_end(&call)?)
        } else if is(notes::FORGET) {
            self.forget_notes(&call).await
        } else if is(FORGET_DELETION) {
            Ok(self.forget_deletion(&call)?)
        } else {
            let text = format!(
                "Agent entity operation '{}' is not supported.",
                call.operation
            );
            Err(Error::new(ErrorKind::Unsupported, text).into())
        }
    }
}

impl EntityHandler for DurableAgent {
    fn call(&self, call: EntityCall) -> BoxFuture<'_, Result<EntityReply, Fault>> {
        Box::pin(self.0.call(call))
    }
}

impl fmt::Debug for DurableAgent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DurableAgent")
            .field("name", &self.0.name)
            .field("version", &self.0.version)
            .field("history", &self.0.history)
            .field("retention", &self.0.retention)
            .field("time_to_live", &self.0.time_to_live)
            .field("has_journal", &self.0.journal.is_some())
            .finish_non_exhaustive()
    }
}

fn replace(state: SessionState, result: Option<Value>) -> EntityReply {
    EntityReply {
        state: StateWrite::Replace(Value::Object(state.into_json()).to_string()),
        result,
        ..EntityReply::default()
    }
}
