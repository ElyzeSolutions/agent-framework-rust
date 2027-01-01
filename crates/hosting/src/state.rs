//! The agent of a server and its sessions.

use std::sync::Arc;

use agent_framework_agent::{SessionKey, SessionStore};
use agent_framework_core::telemetry::{error_name, features, mark_feature_used};
use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Error, ErrorKind, Result};
use agent_framework_core::{
    Agent, AgentStream, BoxFuture, RunRequest, Session, StateId, StopToken, StreamWatch, share,
};
use tokio::sync::OnceCell;

use crate::owner::hash_of;
use crate::restarts::Restarts;
use crate::sessions::release;
use crate::{Owner, RecentSessions, TurnGuard, Turns, new_id};

type Factory = Box<dyn Fn() -> BoxFuture<'static, Result<Arc<dyn Agent>>> + Send + Sync>;

/// The agent of a server, and the sessions of its conversations. A clone is the same state.
///
/// It has no route and knows no protocol. A program with its own routes can use it alone:
///
/// ```
/// use agent_framework_core::types::{AgentResponse, Result};
/// use agent_framework_core::{AgentStream, RunRequest, StopToken};
/// use agent_framework_hosting::{AgentState, Owner};
///
/// async fn answer(state: &AgentState, user: &str, chat: &str, text: &str) -> Result<AgentResponse> {
///     let key = state.key(&Owner::new(user)?, chat)?;
///     let stop = StopToken::new();
///     let session = state.open(&key, &stop).await?;
///     let agent = state.agent().await?;
///     let request = RunRequest::new(text);
///     session.run(&*agent, request, &stop, AgentStream::finish).await
/// }
/// ```
#[derive(Clone)]
pub struct AgentState(Arc<Inner>);

struct Inner {
    name: Arc<str>,
    /// The program gave the name. Else it is the id of the agent.
    has_name: bool,
    source: Arc<Source>,
    store: Arc<dyn SessionStore>,
    turns: Turns<SessionKey>,
    restarts: Restarts,
}

enum Source {
    Ready(Arc<dyn Agent>),
    Once(Factory, OnceCell<Arc<dyn Agent>>),
    EachTime(Factory),
}

impl std::fmt::Debug for AgentState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentState")
            .field("name", &self.0.name)
            .finish_non_exhaustive()
    }
}

impl AgentState {
    /// The state of this agent. Its sessions stay in memory: see [`RecentSessions`].
    ///
    /// The name of the agent is a part of the keys of its sessions. Without a name it is the id, which can be new in each process.
    pub fn new(agent: impl Agent + 'static) -> Self {
        let agent: Arc<dyn Agent> = share(agent, |it| it);
        let info = agent.info();
        let has_name = info.name.is_some();
        let name = info.name.as_ref().unwrap_or(&info.id);
        Self::with_source(Arc::clone(name), has_name, Source::Ready(agent))
    }

    /// An agent that the first request makes. All requests use this one. When it fails, the next request tries again.
    ///
    /// An agent that keeps something itself, for example a workflow, is refused here and in [`new`](Self::new): it would give the state
    /// of one person to the next one. Use [`from_factory_each_time`](Self::from_factory_each_time) or `WorkflowState`.
    pub fn from_factory<A, F>(
        name: impl Into<Arc<str>>,
        make: impl Fn() -> F + Send + Sync + 'static,
    ) -> Self
    where
        A: Agent + 'static,
        F: Future<Output = Result<A>> + Send + 'static,
    {
        Self::with_source(
            name.into(),
            true,
            Source::Once(factory(make), OnceCell::new()),
        )
    }

    /// A new agent for each run, for example with the rights of one person.
    pub fn from_factory_each_time<A, F>(
        name: impl Into<Arc<str>>,
        make: impl Fn() -> F + Send + Sync + 'static,
    ) -> Self
    where
        A: Agent + 'static,
        F: Future<Output = Result<A>> + Send + 'static,
    {
        Self::with_source(name.into(), true, Source::EachTime(factory(make)))
    }

    fn with_source(name: Arc<str>, has_name: bool, source: Source) -> Self {
        Self(Arc::new(Inner {
            name,
            has_name,
            source: Arc::new(source),
            store: Arc::new(RecentSessions::default()),
            turns: Turns::default(),
            restarts: Restarts::new(),
        }))
    }

    /// Keeps the sessions here.
    #[must_use]
    pub fn sessions(self, store: Arc<dyn SessionStore>) -> Self {
        Self(Arc::new(Inner {
            name: Arc::clone(&self.0.name),
            has_name: self.0.has_name,
            source: Arc::clone(&self.0.source),
            store,
            turns: Turns::default(),
            restarts: Restarts::new(),
        }))
    }

    /// The name of the agent.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.0.name
    }

    /// The name that the program gave the agent, and nothing for an agent that has only an id.
    #[must_use]
    pub fn given_name(&self) -> Option<&str> {
        self.0.has_name.then(|| self.name())
    }

    /// The agent. This waits as long as the function of the program: see [`unless_stopped`].
    ///
    /// # Errors
    ///
    /// The factory of the program failed, or all requests would share an agent that keeps something itself.
    pub async fn agent(&self) -> Result<Arc<dyn Agent>> {
        mark_feature_used(features::HOSTING);
        let agent = match &*self.0.source {
            Source::Ready(agent) => Arc::clone(agent),
            Source::Once(make, made) => Arc::clone(made.get_or_try_init(make).await?),
            Source::EachTime(make) => {
                let agent = make().await?;
                // A copy of a workflow, or a tool with an old agent behind it, has the memory of the request before.
                if StateId::take_all(&agent.state_ids()) {
                    return Ok(agent);
                }
                return refuse(
                    "The function gave an agent that remembers something of an earlier request, so two people would share it. Make this \
                     agent, and each one behind its tools, new for each request.",
                );
            }
        };
        if agent.keeps_state() {
            return refuse(
                "This agent keeps the state of its conversation itself, or an agent behind one of its tools does it. So all requests would \
                 share it. Make a new one for each request, or host a workflow with `WorkflowState`.",
            );
        }
        Ok(agent)
    }

    /// The store of the sessions.
    #[must_use]
    pub fn session_store(&self) -> &Arc<dyn SessionStore> {
        &self.0.store
    }

    /// The key of a session of this owner with this agent.
    ///
    /// # Errors
    ///
    /// The id is empty, or the agent has a blank name.
    pub fn key(&self, owner: &Owner, session_id: &str) -> Result<SessionKey> {
        let key = SessionKey::new(session_id)?;
        key.with("agent", &*self.0.name)?
            .with("user", owner.as_str())
    }

    /// A copy of a session. When there is none, a new one is saved first.
    ///
    /// Use [`open`](Self::open) for a run: it also lets two runs in one conversation wait for each other.
    ///
    /// # Errors
    ///
    /// The store failed.
    pub async fn session(&self, key: &SessionKey) -> Result<Session> {
        let _turn = self.0.turns.wait(key).await;
        let session = if let Some(session) = self.0.store.load(key).await? {
            session
        } else {
            let session = self.new_session(key)?;
            self.0.store.save(key, &session).await?;
            session
        };
        // A copy is no run.
        release(&session);
        Ok(session)
    }

    /// Saves a session. For an empty one in the place of the old one use [`start_again`](Self::start_again).
    ///
    /// # Errors
    ///
    /// The store failed. A store can refuse a session that takes the place of one that nobody loaded.
    pub async fn set_session(&self, key: &SessionKey, session: &Session) -> Result<()> {
        self.0.store.save(key, session).await
    }

    /// Puts an empty session in the place of the old one, for a person who wants a new conversation. A run that still works in the old one
    /// ends first, else it would save the old one again.
    ///
    /// The new session has an id of its own, not the one of the key: a history outside of the agent finds its messages with the id, so
    /// the id of the key would bring the old conversation back. When the store forgets the new session, the next one with this key has the
    /// same new id. Only a new process does not know it, so a program with a history outside of the agent needs a store that stays.
    ///
    /// # Errors
    ///
    /// The store failed, or somebody stopped it while it waited.
    pub async fn start_again(&self, key: &SessionKey, stop: &StopToken) -> Result<()> {
        let work = async {
            let _turn = self.0.turns.wait(key).await;
            let session = Session::new();
            self.0.restarts.add(key, &session);
            // A store can refuse a session that takes the place of one that nobody loaded.
            self.0.store.delete(key).await?;
            self.0.store.save(key, &session).await
        };
        unless_stopped(stop, work).await
    }

    /// Opens a session for a run, or starts a new one. The next run with the same key waits until this one is dropped: else the last
    /// one to save would delete the messages of the other one.
    ///
    /// # Errors
    ///
    /// The store failed, or somebody stopped the run while it waited.
    pub async fn open(&self, key: &SessionKey, stop: &StopToken) -> Result<OpenSession> {
        let opened = self.open_existing(key, stop).await?;
        match opened {
            Ok(session) => Ok(session),
            Err(turn) => Ok(self.opened(key, self.new_session(key)?, turn)),
        }
    }

    /// The same as [`open`](Self::open), but it starts no new session.
    ///
    /// # Errors
    ///
    /// The store failed, or somebody stopped the run while it waited.
    pub async fn open_known(
        &self,
        key: &SessionKey,
        stop: &StopToken,
    ) -> Result<Option<OpenSession>> {
        Ok(self.open_existing(key, stop).await?.ok())
    }

    /// Opens a copy of a session under another key, for a conversation that can have more than one next step. The first session stays
    /// as it is, and other runs can go on after it at the same time.
    ///
    /// # Errors
    ///
    /// The store failed, or somebody stopped the run while it waited.
    pub async fn open_branch(
        &self,
        from: &SessionKey,
        to: &SessionKey,
        stop: &StopToken,
    ) -> Result<Option<OpenSession>> {
        let work = async {
            let turn = self.0.turns.wait(to).await;
            let session = self.0.store.load(from).await?;
            Ok(session.map(|session| self.opened(to, session, turn)))
        };
        unless_stopped(stop, work).await
    }

    async fn open_existing(
        &self,
        key: &SessionKey,
        stop: &StopToken,
    ) -> Result<std::result::Result<OpenSession, TurnGuard>> {
        let work = async {
            let turn = self.0.turns.wait(key).await;
            Ok(match self.0.store.load(key).await? {
                Some(session) => Ok(self.opened(key, session, turn)),
                None => Err(turn),
            })
        };
        unless_stopped(stop, work).await
    }

    /// A session for a key that the store does not know.
    fn new_session(&self, key: &SessionKey) -> Result<Session> {
        match self.0.restarts.session(key) {
            Some(session) => Ok(session),
            None => new_session(key),
        }
    }

    fn opened(&self, key: &SessionKey, session: Session, turn: TurnGuard) -> OpenSession {
        OpenSession {
            session,
            key: key.clone(),
            store: Some(Arc::clone(&self.0.store)),
            _turn: Some(turn),
        }
    }

    /// Opens a new session for one run of this owner. The store is not asked and gets nothing.
    ///
    /// # Errors
    ///
    /// The name of the agent or of the owner cannot be a part of a key.
    pub fn passing(&self, owner: &Owner) -> Result<OpenSession> {
        let key = self.key(owner, &new_id("run"))?;
        Ok(OpenSession {
            session: new_session(&key)?,
            key,
            store: None,
            _turn: None,
        })
    }

    /// How many conversations have a run now, or wait for one.
    #[must_use]
    pub fn busy_sessions(&self) -> usize {
        self.0.turns.busy()
    }
}

/// Does this work, or ends with an error of the kind `Cancelled` when somebody stops the token before. The work is dropped then.
///
/// It is for steps before the run that know no token, for example [`AgentState::agent`]: the function of the program can wait for
/// another server.
///
/// # Errors
///
/// The work failed, or somebody stopped it.
pub async fn unless_stopped<T>(
    stop: &StopToken,
    work: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::select! {
        biased;
        reason = stop.stopped() => Err(Error::new(ErrorKind::Cancelled, reason.as_str())),
        end = work => end,
    }
}

fn factory<A, F>(make: impl Fn() -> F + Send + Sync + 'static) -> Factory
where
    A: Agent + 'static,
    F: Future<Output = Result<A>> + Send + 'static,
{
    Box::new(move || {
        let agent = make();
        Box::pin(async move { Ok(Arc::new(agent.await?) as Arc<dyn Agent>) })
    })
}

/// A new session. Its id depends on all parts of the key: a history outside of the agent finds its messages with it, and two people
/// can have the same id for a conversation.
fn new_session(key: &SessionKey) -> Result<Session> {
    Ok(Session::with_id(id_of(key)?))
}

/// One text for all parts of a key.
pub(crate) fn id_of(key: &SessionKey) -> Result<String> {
    let mut id = key.session_id().to_owned();
    for (name, value) in key.owners() {
        id = hash_of(&[name, value, &id])?;
    }
    Ok(id)
}

/// The session of one run. Other runs with the same key wait until it is dropped.
#[must_use = "the next run with this session starts when this value is dropped"]
pub struct OpenSession {
    session: Session,
    key: SessionKey,
    /// None: nobody wants the session after this run.
    store: Option<Arc<dyn SessionStore>>,
    _turn: Option<TurnGuard>,
}

impl std::fmt::Debug for OpenSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OpenSession")
    }
}

impl Drop for OpenSession {
    fn drop(&mut self) {
        // The agent can still have a clone.
        release(&self.session);
    }
}

impl OpenSession {
    /// The session. It is a copy of the one in the store.
    #[must_use]
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// Saves the session.
    ///
    /// # Errors
    ///
    /// The store failed.
    pub async fn save(&self) -> Result<()> {
        match &self.store {
            Some(store) => store.save(&self.key, &self.session).await,
            None => Ok(()),
        }
    }

    /// Saves nothing from now on, for a caller who wants nothing kept.
    pub fn forget(&mut self) {
        self.store = None;
    }

    /// Saves the session from now on with another key. The one with the old key stays as it is.
    pub fn keep_as(&mut self, key: SessionKey) {
        self.key = key;
    }

    /// Runs the agent in this session and saves the session after it, also when the run failed: tools can have run.
    ///
    /// Call it in a [`Work`](crate::Work). A dropped call saves nothing.
    ///
    /// # Errors
    ///
    /// The run failed, or the store failed after a good run.
    pub async fn run<T, B: Future<Output = Result<T>>>(
        &self,
        agent: &dyn Agent,
        mut request: RunRequest,
        stop: &StopToken,
        read: impl FnOnce(AgentStream) -> B,
    ) -> Result<T> {
        request.session = Some(self.session.clone());
        request.stop = stop.clone();
        let mut run = agent.respond(request).watch(ShareThread);
        // An agent that does not look at its token stops too.
        run.follow(stop);
        // The run ends with its stream, before the session is saved.
        let end = read(run).await;
        match (end, self.save().await) {
            (Ok(answer), saved) => saved.map(|()| answer),
            (Err(error), saved) => {
                if let Err(second) = saved {
                    tracing::warn!(kind = %error_name(&second), "the session of a failed run was not saved");
                }
                Err(error)
            }
        }
    }
}

/// Lets other tasks work between the updates of a run.
///
/// An agent can have its next update always ready. Then its reader never waits, and in a runtime with one thread nobody else could work,
/// also not the one who stops the run.
struct ShareThread;

impl StreamWatch<AgentResponseUpdate, AgentResponse> for ShareThread {
    fn update(
        &mut self,
        update: AgentResponseUpdate,
    ) -> BoxFuture<'_, Result<AgentResponseUpdate>> {
        Box::pin(async {
            tokio::task::coop::consume_budget().await;
            Ok(update)
        })
    }
}

/// The caller learns nothing about a mistake of the program, so the author reads it in the log.
fn refuse<T>(text: &'static str) -> Result<T> {
    // Safe in a log: `text` is a sentence of this file.
    tracing::error!("{text}");
    Err(Error::new(ErrorKind::InvalidValue, text))
}
