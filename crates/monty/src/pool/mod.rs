//! The interpreter in worker processes of the crate `monty-pool`.

mod session;
mod values;

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use monty_pool::{MountSpec, MountSpecMode, Pool, PoolConfig, PoolError, ReplConfig};
use monty_types::ResourceLimits as MontyLimits;
use tokio::sync::OnceCell;
use tokio::task::spawn_blocking;

use super::{FileMount, MontyError, MontyRuntime, MountMode, Program, ResourceLimits, Started};
use session::Session;

/// How many programs run at the same time.
const PROCESSES: usize = 32;
/// How long a program waits for a free process.
const WAIT: Duration = Duration::from_secs(10);

/// Runs each program in a new process of the program `monty`, which the crate `monty-runtime` installs. The process has no variables of this
/// one.
///
/// The processes start with the first code. They belong to the Tokio runtime of that code, so use one runtime for all of it.
pub struct PoolRuntime {
    config: PoolConfig,
    pool: OnceCell<Pool>,
}

impl fmt::Debug for PoolRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PoolRuntime")
            .field("started", &self.pool.initialized())
            .finish_non_exhaustive()
    }
}

impl PoolRuntime {
    /// Uses this program. It is the path of `monty`. No program is searched for.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self::with_processes(program, PROCESSES)
    }

    /// The same, but at most `most` programs of the model run at the same time. The usual number is 32. Another one waits up to 10 seconds,
    /// and then it is [`MontyError::Unavailable`].
    pub fn with_processes(program: impl Into<PathBuf>, most: usize) -> Self {
        let config = PoolConfig {
            min_processes: 0,
            max_processes: most.max(1),
            checkout_timeout: Some(WAIT),
            // Nothing of a program is left for the next one.
            max_checkouts_per_worker: Some(1),
            ..PoolConfig::subprocess(program)
        };
        Self {
            config,
            pool: OnceCell::new(),
        }
    }

    async fn begin(&self, program: Program) -> Result<Started, MontyError> {
        let mounts = program.mounts;
        let mounts =
            spawn_blocking(move || mounts.iter().map(mount).collect::<Result<Vec<_>, _>>());
        let mounts = mounts
            .await
            .map_err(|error| MontyError::Runtime(error.to_string()))??;
        let pool = self.pool.get_or_try_init(|| Pool::new(self.config.clone()));
        let pool = pool.await.map_err(|error| unavailable(&error))?;
        let config = ReplConfig {
            script_name: program.script_name.to_owned(),
            limits: Some(limits(&program.limits)),
            type_check: program.type_stubs.is_some(),
            type_check_stubs: program.type_stubs,
            ..ReplConfig::default()
        };
        let checkout = pool
            .checkout(&config)
            .await
            .map_err(|error| unavailable(&error))?;
        let mut session = Session::new(checkout, program.output, program.limits);
        let step = session.start(program.code, mounts).await?;
        Ok((Box::new(session), step))
    }
}

impl MontyRuntime for PoolRuntime {
    fn start(&self, program: Program) -> BoxFuture<'_, Result<Started, MontyError>> {
        Box::pin(self.begin(program))
    }
}

/// Before the code runs, each error says that there is no interpreter.
fn unavailable(error: &PoolError) -> MontyError {
    MontyError::Unavailable(error.to_string())
}

fn mount(mount: &FileMount) -> Result<MountSpec, MontyError> {
    let mode = match mount.mode() {
        MountMode::Overlay => MountSpecMode::Overlay,
        MountMode::ReadOnly => MountSpecMode::ReadOnly,
        MountMode::ReadWrite => MountSpecMode::ReadWrite,
    };
    let spec = MountSpec::new(mount.mount_path(), mount.host_path(), mode);
    let mut spec = spec.map_err(|error| MontyError::Runtime(error.to_string()))?;
    spec.write_bytes_limit = mount.write_limit();
    Ok(spec)
}

fn limits(limits: &ResourceLimits) -> MontyLimits {
    let usual = MontyLimits::default();
    MontyLimits {
        max_feed_duration: limits.max_feed_duration,
        max_turn_duration: limits.max_turn_duration,
        max_memory: limits.max_memory,
        gc_interval: limits.gc_interval,
        max_recursion_depth: limits
            .max_recursion_depth
            .unwrap_or(usual.max_recursion_depth),
        max_suspensions: limits.max_suspensions,
        max_total_sleep: limits.max_total_sleep,
    }
}
