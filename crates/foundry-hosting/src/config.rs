//! What the service tells the program at its start, in variables of the environment.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use agent_framework_core::Environment;
use agent_framework_core::types::{Error, ErrorKind, Result};

/// The variable with the id of the sandbox. Each sandbox serves one session of one user.
pub(crate) const SESSION_ID: &str = "FOUNDRY_AGENT_SESSION_ID";
pub(crate) const SESSION_GUID: &str = "FOUNDRY_AGENT_SESSION_GUID";
const HOSTED: &str = "FOUNDRY_HOSTING_ENVIRONMENT";
const SILENCE: &str = "SSE_KEEPALIVE_INTERVAL";
const SHUTDOWN: &str = "AGENTSERVER_GRACEFUL_SHUTDOWN_TIMEOUT_SECONDS";
const STATE_ROOT: &str = "AGENTSERVER_STATE_ROOT";

/// The settings of a host.
///
/// The service sets all of them. On your own machine nothing is set, and the defaults are good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostConfig {
    /// The name of the agent, `FOUNDRY_AGENT_NAME`.
    pub agent_name: String,
    /// The version of the agent, `FOUNDRY_AGENT_VERSION`.
    pub agent_version: String,
    /// The stable id of the agent, `FOUNDRY_AGENT_ID`.
    pub agent_guid: String,
    /// True in a container of the service, `FOUNDRY_HOSTING_ENVIRONMENT`. Then each request must name its user, and the state goes to
    /// the service.
    pub is_hosted: bool,
    /// The address of the project, `FOUNDRY_PROJECT_ENDPOINT`.
    pub project_endpoint: String,
    /// The resource of the project, `FOUNDRY_PROJECT_ARM_ID`.
    pub project_id: String,
    /// The session that this sandbox serves, `FOUNDRY_AGENT_SESSION_ID`.
    pub session_id: String,
    /// The start of this session, `FOUNDRY_AGENT_SESSION_GUID`.
    pub session_guid: String,
    /// The port, `PORT`. The default is 8088.
    pub port: u16,
    /// How long a stream may be silent before the caller gets a comment, `SSE_KEEPALIVE_INTERVAL` in seconds. The default is 15 seconds,
    /// and 0 turns it off.
    pub silence: Option<Duration>,
    /// How long open requests may go on after the end began, `AGENTSERVER_GRACEFUL_SHUTDOWN_TIMEOUT_SECONDS`. The default is 30 seconds.
    pub shutdown_timeout: Duration,
    /// The folder of the state on your own machine, `AGENTSERVER_STATE_ROOT`. The default is `.agentserver` in your home folder.
    pub state_root: PathBuf,
}

impl Default for HostConfig {
    /// A host on your own machine.
    fn default() -> Self {
        Self {
            agent_name: String::new(),
            agent_version: String::new(),
            agent_guid: String::new(),
            is_hosted: false,
            project_endpoint: String::new(),
            project_id: String::new(),
            session_id: String::new(),
            session_guid: String::new(),
            port: 8088,
            silence: Some(Duration::from_secs(15)),
            shutdown_timeout: Duration::from_secs(30),
            state_root: PathBuf::from(".agentserver"),
        }
    }
}

impl HostConfig {
    /// Reads the variables. An empty variable of a text counts as absent.
    ///
    /// # Errors
    ///
    /// A variable has a value that makes no sense. A host must not start with a guess.
    pub fn read(environment: &Environment) -> Result<Self> {
        Self::from_variables(&|name| environment.get(name))
    }

    pub(crate) fn from_variables(get: &dyn Fn(&str) -> Option<String>) -> Result<Self> {
        let text = |name| get(name).unwrap_or_default();
        let is_hosted = !text(HOSTED).is_empty();
        let session_guid = text(SESSION_GUID);
        check_guid(&session_guid, is_hosted)?;
        let seconds = |name: &str, usual| -> Result<Duration> {
            let given = number(get, name)?;
            // A number below zero means "off", as zero does.
            Ok(given.map_or(usual, |given| {
                Duration::from_secs(u64::try_from(given).unwrap_or(0))
            }))
        };
        let usual = Self::default();
        let silence = seconds(SILENCE, usual.silence.unwrap_or_default())?;
        Ok(Self {
            agent_name: text("FOUNDRY_AGENT_NAME"),
            agent_version: text("FOUNDRY_AGENT_VERSION"),
            agent_guid: text("FOUNDRY_AGENT_ID"),
            is_hosted,
            project_endpoint: text("FOUNDRY_PROJECT_ENDPOINT"),
            project_id: text("FOUNDRY_PROJECT_ARM_ID"),
            session_id: text(SESSION_ID),
            session_guid,
            port: port(number(get, "PORT")?, usual.port)?,
            silence: Some(silence).filter(|silence| !silence.is_zero()),
            shutdown_timeout: seconds(SHUTDOWN, usual.shutdown_timeout)?,
            state_root: state_root(get),
        })
    }

    /// `name:version`, or only the name.
    #[must_use]
    pub fn agent_id(&self) -> String {
        if self.agent_name.is_empty() || self.agent_version.is_empty() {
            return self.agent_name.clone();
        }
        format!("{}:{}", self.agent_name, self.agent_version)
    }

    /// The variables that give these settings again.
    fn variables(&self) -> Environment {
        let seconds = |time: Duration| time.as_secs().to_string();
        let hosted = if self.is_hosted { "hosted" } else { "" };
        [
            ("FOUNDRY_AGENT_NAME", self.agent_name.clone()),
            ("FOUNDRY_AGENT_VERSION", self.agent_version.clone()),
            ("FOUNDRY_AGENT_ID", self.agent_guid.clone()),
            (HOSTED, hosted.to_owned()),
            ("FOUNDRY_PROJECT_ENDPOINT", self.project_endpoint.clone()),
            ("FOUNDRY_PROJECT_ARM_ID", self.project_id.clone()),
            (SESSION_ID, self.session_id.clone()),
            (SESSION_GUID, self.session_guid.clone()),
            ("PORT", self.port.to_string()),
            (SILENCE, seconds(self.silence.unwrap_or_default())),
            (SHUTDOWN, seconds(self.shutdown_timeout)),
            (STATE_ROOT, self.state_root.display().to_string()),
        ]
        .into_iter()
        .fold(Environment::empty(), |all, (name, value)| {
            all.with(name, value)
        })
    }
}

/// The id of a start of a session is a part of the state of the service, so a wrong one is refused.
pub(crate) fn check_guid(guid: &str, is_hosted: bool) -> Result<()> {
    let is_hex = |letter: char| matches!(letter, '0'..='9' | 'a'..='f');
    if !is_hosted || guid.is_empty() || (guid.len() == 32 && guid.chars().all(is_hex)) {
        return Ok(());
    }
    Err(wrong(format!(
        "{SESSION_GUID} must be a 32-character lowercase hexadecimal GUID"
    )))
}

fn number(get: &dyn Fn(&str) -> Option<String>, name: &str) -> Result<Option<i64>> {
    let Some(text) = get(name) else {
        return Ok(None);
    };
    let number = text.trim().parse().map_err(|_| {
        wrong(format!(
            "Invalid value for {name}: {text:?} (expected an integer)"
        ))
    })?;
    Ok(Some(number))
}

fn port(given: Option<i64>, usual: u16) -> Result<u16> {
    let Some(given) = given else {
        return Ok(usual);
    };
    let port = u16::try_from(given).ok().filter(|port| *port > 0);
    port.ok_or_else(|| {
        wrong(format!(
            "Invalid value for PORT: {given} (expected 1-65535)"
        ))
    })
}

fn state_root(get: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    let folder = |name| get(name).filter(|path| !path.is_empty());
    if let Some(root) = folder(STATE_ROOT) {
        return root.into();
    }
    let home = folder("HOME").or_else(|| folder("USERPROFILE"));
    PathBuf::from(home.unwrap_or_default()).join(".agentserver")
}

pub(crate) fn wrong(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

/// The settings as they are now. A clone sees the same changes.
///
/// The service can stop a process, keep its memory, and start it again for another session. Then the settings change while the program
/// runs. So ask for them in each request, and keep no copy.
#[derive(Clone)]
pub struct LiveConfig(Arc<RwLock<Arc<Now>>>);

struct Now {
    config: Arc<HostConfig>,
    environment: Environment,
    /// Values of the last restore. They win over the environment of the process.
    restored: BTreeMap<String, String>,
}

impl std::fmt::Debug for LiveConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("LiveConfig").field(&self.now()).finish()
    }
}

impl From<HostConfig> for LiveConfig {
    fn from(config: HostConfig) -> Self {
        let environment = config.variables();
        Self::with(config, environment)
    }
}

impl LiveConfig {
    /// Reads the variables.
    ///
    /// # Errors
    ///
    /// A variable has a value that makes no sense.
    pub fn read(environment: Environment) -> Result<Self> {
        Ok(Self::with(HostConfig::read(&environment)?, environment))
    }

    fn with(config: HostConfig, environment: Environment) -> Self {
        Self(Arc::new(RwLock::new(Arc::new(Now {
            config: Arc::new(config),
            environment,
            restored: BTreeMap::new(),
        }))))
    }

    fn state(&self) -> Arc<Now> {
        Arc::clone(&self.0.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// The settings now.
    #[must_use]
    pub fn now(&self) -> Arc<HostConfig> {
        Arc::clone(&self.state().config)
    }

    /// A variable now: the one of the last restore, or else the one of the process. A program cannot change the environment of its own
    /// process without a risk for other threads, so a restored value is only here.
    #[must_use]
    pub fn variable(&self, name: &str) -> Option<String> {
        let state = self.state();
        let restored = state.restored.get(name).cloned();
        restored.or_else(|| state.environment.get(name))
    }

    /// Takes the values of a restore. It gives a way back.
    pub(crate) fn restore(
        &self,
        session_id: &str,
        values: &BTreeMap<String, String>,
    ) -> Result<impl FnOnce() + use<>> {
        let before = self.state();
        let mut restored = before.restored.clone();
        restored.extend(values.clone());
        restored
            .entry(SESSION_ID.to_owned())
            .and_modify(|id| session_id.clone_into(id))
            .or_insert_with(|| session_id.to_owned());
        let config = HostConfig::from_variables(&|name| {
            let restored = restored.get(name).cloned();
            restored.or_else(|| before.environment.get(name))
        })?;
        let next = Arc::new(Now {
            config: Arc::new(config),
            environment: before.environment.clone(),
            restored,
        });
        self.set(next);
        let live = self.clone();
        Ok(move || live.set(before))
    }

    fn set(&self, next: Arc<Now>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = next;
    }
}
