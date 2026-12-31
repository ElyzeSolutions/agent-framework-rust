//! The settings of the hooks, and how a run gets its emitter from them.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{AgentInfo, MiddlewareSet};
use agent_hooks::{
    AgentContext, AgentContextBuilder, ApprovalOutcome, ApprovalRequest, ApprovalResolution,
    ApprovalResolver, CompositionConfig, EnforcementMode, IdentityProvider, InterceptionEmitter,
    InterceptionRecord, Interceptor, Verdict,
};
use async_trait::async_trait;
use tokio::sync::Mutex;

use crate::agent::AgentSeam;
use crate::chat::ChatSeam;
use crate::declaration::Declared;
use crate::run::{Pair, SharedPair};
use crate::tool::ToolSeam;

/// The name of this framework in the contract. It is the one of Python and .NET too, so a hook needs one rule for all of them.
const FRAMEWORK: &str = "agent-framework";

/// How long a hook can think. The contract recommends this time.
const TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) type RecordSink = Arc<dyn Fn(&InterceptionRecord) + Send + Sync>;

/// Hooks for the runs of an agent, one session of the contract for each run.
///
/// This is `create_agent_hooks_middleware` of the Python version.
///
/// ```
/// use agent_framework_agent_hooks::{AgentHooks, sdk};
/// use sdk::{AgentContext, Interceptor, Verdict};
///
/// struct NoSecrets;
///
/// #[async_trait::async_trait]
/// impl Interceptor for NoSecrets {
///     async fn intercept(&self, context: &AgentContext) -> Verdict {
///         let has_secret = context.get("target").is_some_and(|target| target.to_string().contains("secret"));
///         if has_secret {
///             return Verdict::deny(Some("egress_blocked".to_owned()), None);
///         }
///         Verdict::allow()
///     }
/// }
///
/// # fn main() -> agent_framework_core::types::Result<()> {
/// let middleware = AgentHooks::new().interceptor(NoSecrets).middleware()?;
/// // `ChatAgent::builder(client).middleware(middleware)`
/// # Ok(())
/// # }
/// ```
#[must_use = "the hooks work only when an agent has the middleware"]
pub struct AgentHooks {
    interceptors: Vec<(Option<String>, Arc<dyn Interceptor>)>,
    resolver: Option<Arc<dyn ApprovalResolver>>,
    mode: EnforcementMode,
    composition: CompositionConfig,
    identity: Identity,
    timeout: Option<Duration>,
    record_sink: Option<RecordSink>,
}

impl Default for AgentHooks {
    fn default() -> Self {
        Self {
            interceptors: Vec::new(),
            resolver: None,
            mode: EnforcementMode::Enforce,
            composition: CompositionConfig::default(),
            identity: Identity::JcsSha256,
            timeout: Some(TIMEOUT),
            record_sink: None,
        }
    }
}

impl AgentHooks {
    /// No hook yet. At least one is necessary.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a hook. All of them see each event, in the order in which they were added.
    pub fn interceptor(self, interceptor: impl Interceptor + 'static) -> Self {
        self.shared_interceptor(None, Arc::new(interceptor))
    }

    /// Adds a hook with a name. The name is in the records, so it must say nothing about a person.
    pub fn named(self, name: impl Into<String>, interceptor: impl Interceptor + 'static) -> Self {
        self.shared_interceptor(Some(name.into()), Arc::new(interceptor))
    }

    /// Adds a hook that other parts of the program use too.
    pub fn shared_interceptor(
        mut self,
        name: Option<String>,
        interceptor: Arc<dyn Interceptor>,
    ) -> Self {
        self.interceptors.push((name, interceptor));
        self
    }

    /// Asks somebody when a hook says no and allows that a person decides. Without it, the no stands.
    pub fn resolver(mut self, resolver: impl ApprovalResolver + 'static) -> Self {
        self.resolver = Some(Arc::new(resolver));
        self
    }

    /// Whether a no counts. With [`EnforcementMode::EvaluateOnly`], the hooks only watch, and nothing changes.
    pub fn mode(mut self, mode: EnforcementMode) -> Self {
        self.mode = mode;
        self
    }

    /// How the answers of several hooks become one. The first no counts when nobody says something else.
    pub fn composition(mut self, composition: CompositionConfig) -> Self {
        self.composition = composition;
        self
    }

    /// How a record names the exact value that the hooks saw. Without it, that is the SHA-256 of its JSON.
    pub fn identity_provider(mut self, provider: IdentityProvider) -> Self {
        self.identity = Identity::from(provider);
        self
    }

    /// How long one hook, or the resolver, can think. After that the answer is no. The time is 5 seconds when nobody sets it; with
    /// `None`, a hook that hangs holds its run until somebody stops it.
    pub fn timeout(mut self, timeout: impl Into<Option<Duration>>) -> Self {
        self.timeout = timeout.into();
        self
    }

    /// Gets a record of each event, right after the hooks decided. A record has no text of the conversation.
    ///
    /// It runs while the event waits, so it must be fast.
    pub fn record_sink(
        mut self,
        sink: impl Fn(&InterceptionRecord) + Send + Sync + 'static,
    ) -> Self {
        self.record_sink = Some(Arc::new(sink));
        self
    }

    /// Makes the middleware. Put it into one agent, before all other middleware.
    ///
    /// # Errors
    ///
    /// There is no hook, or the identity provider has a name that the contract does not allow.
    pub fn middleware(self) -> Result<MiddlewareSet> {
        if self.interceptors.is_empty() {
            return Err(no_hooks("The agent hooks require at least one interceptor"));
        }
        // A wrong name must not wait for the first run.
        self.identity.provider()?;
        Ok(bundle(Bundle::PerRun(self)))
    }

    fn emitter(&self) -> Result<InterceptionEmitter> {
        let resolver = self.resolver.as_ref().map(|resolver| {
            let resolver = Arc::clone(resolver);
            let limit = self.timeout;
            Box::new(BoundedResolver { resolver, limit }) as Box<dyn ApprovalResolver>
        });
        let mut emitter = InterceptionEmitter::new(self.mode, resolver);
        emitter.set_composition(self.composition);
        let is_set = emitter.set_identity_provider(self.identity.provider()?);
        is_set.map_err(|(_, text)| Error::new(ErrorKind::InvalidValue, text))?;
        if let Some(timeout) = self.timeout {
            emitter.set_timeout(timeout);
        }
        for (name, interceptor) in &self.interceptors {
            let interceptor = Box::new(Shared(Arc::clone(interceptor)));
            emitter.register_at(interceptor, name.clone(), None);
        }
        Ok(emitter)
    }
}

/// An emitter without a hook says no to everything, so an agent with it can never run.
pub(crate) fn no_hooks(text: &str) -> Error {
    let text =
        format!("{text} (an emitter with zero interceptors fails closed on every emission).");
    Error::new(ErrorKind::InvalidValue, text)
}

/// Where the emitter of a run comes from. The three middleware share one value, so they know each other.
pub(crate) enum Bundle {
    /// A new one for each run.
    PerRun(AgentHooks),
    /// A new one for each run, from a document.
    Declared(Declared),
    /// The one of the program.
    HostOwned(SharedPair),
}

impl Bundle {
    /// The session for a run of this agent, and whether the program owns it.
    pub(crate) fn open(&self, agent: &AgentInfo) -> Result<(SharedPair, bool)> {
        let (mut emitter, sink) = match self {
            Self::HostOwned(pair) => return Ok((Arc::clone(pair), true)),
            Self::PerRun(hooks) => (hooks.emitter()?, hooks.record_sink.as_ref()),
            Self::Declared(declared) => (declared.emitter()?, declared.record_sink()),
        };
        if let Some(sink) = sink {
            let sink = Arc::clone(sink);
            emitter.set_record_sink(move |record| sink(record));
        }
        let pair = Pair {
            emitter,
            builder: builder_for(agent),
        };
        Ok((Arc::new(Mutex::new(pair)), false))
    }
}

/// The builder for one session of this agent. The contract wants an id that is not empty.
fn builder_for(agent: &AgentInfo) -> AgentContextBuilder {
    let name = agent.name.as_deref().filter(|name| !name.is_empty());
    let id = Some(agent.id.as_ref()).filter(|id| !id.is_empty());
    let id = id.or(name).unwrap_or("agent");
    let session = uuid::Uuid::new_v4().simple().to_string();
    AgentContextBuilder::new(id, FRAMEWORK, &session)
}

/// The middleware for all three places.
pub(crate) fn bundle(bundle: Bundle) -> MiddlewareSet {
    mark_feature_used(features::AGENT_HOOKS);
    let bundle = Arc::new(bundle);
    MiddlewareSet::new()
        .with_agent(AgentSeam(Arc::clone(&bundle)))
        .with_chat(ChatSeam(Arc::clone(&bundle)))
        .with_tool(ToolSeam(bundle))
}

/// The same hook in the emitters of several runs.
pub(crate) struct Shared(pub(crate) Arc<dyn Interceptor>);

#[async_trait]
impl Interceptor for Shared {
    async fn intercept(&self, context: &AgentContext) -> Verdict {
        self.0.intercept(context).await
    }

    fn name(&self) -> Option<String> {
        self.0.name()
    }
}

/// The emitter limits only the hooks. A person who never answers would hold the run for ever.
struct BoundedResolver {
    resolver: Arc<dyn ApprovalResolver>,
    limit: Option<Duration>,
}

#[async_trait]
impl ApprovalResolver for BoundedResolver {
    async fn resolve(&self, request: ApprovalRequest<'_>) -> ApprovalResolution {
        let identity = request.context_identity.clone();
        let answer = self.resolver.resolve(request);
        let Some(limit) = self.limit else {
            return answer.await;
        };
        tokio::time::timeout(limit, answer)
            .await
            .unwrap_or(ApprovalResolution {
                outcome: ApprovalOutcome::Unresolved,
                context_identity: identity,
                verdict: None,
            })
    }
}

type IdentityFn = Arc<dyn Fn(&AgentContext) -> String + Send + Sync>;

/// An identity provider that the emitters of several runs can use.
enum Identity {
    JcsSha256,
    Null,
    Custom(String, IdentityFn),
}

impl From<IdentityProvider> for Identity {
    fn from(provider: IdentityProvider) -> Self {
        match provider {
            IdentityProvider::JcsSha256 => Self::JcsSha256,
            IdentityProvider::Null => Self::Null,
            IdentityProvider::Custom { name, f } => Self::Custom(name, Arc::from(f)),
        }
    }
}

impl Identity {
    fn provider(&self) -> Result<IdentityProvider> {
        match self {
            Self::JcsSha256 => Ok(IdentityProvider::JcsSha256),
            Self::Null => Ok(IdentityProvider::Null),
            Self::Custom(name, make) => {
                let make = Arc::clone(make);
                let provider = IdentityProvider::custom(name, move |context| make(context));
                provider.map_err(|(_, text)| Error::new(ErrorKind::InvalidValue, text))
            }
        }
    }
}
