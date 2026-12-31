//! What a container can do.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::shell::buffer::OutputLimits;
use crate::shell::executor::{CommandHook, ShellApproval};
use crate::shell::host::{Host, ThisHost};
use crate::shell::{ShellMode, ShellPolicy};

/// How [`DockerShellTool`](super::DockerShellTool) works. The usual values let a command reach neither the network nor the files of this computer.
#[derive(Clone)]
pub struct DockerShellOptions {
    /// The full path of `docker` or of a program with the same commands, such as `podman`. On Windows it needs its ending. A path says that
    /// a file is there, and not that you can trust it.
    pub docker_binary: String,
    /// The image. It needs the [`Self::shell`], and `sleep` for a session.
    pub image: String,
    /// The name of the container of a session. Without it each tool has a name of its own.
    pub container_name: Option<String>,
    /// One container for all commands, or one for each.
    pub mode: ShellMode,
    /// A folder of this computer that the container sees as its [`Self::workdir`].
    pub host_workdir: Option<PathBuf>,
    /// The working directory in the container.
    pub workdir: String,
    /// Commands can only read [`Self::host_workdir`].
    pub mount_readonly: bool,
    /// The network of the container.
    pub network: String,
    /// The most memory, for example `512m`.
    pub memory: String,
    /// The most processes.
    pub pids_limit: u32,
    /// The user and the group in the container, for example `65534:65534`.
    pub user: String,
    /// Commands cannot change the files of the image.
    pub read_only_root: bool,
    /// More options for `docker run`, as they are. They can take away the whole protection of the container, so they must come from the
    /// program: never from a person or a model.
    pub unsafe_extra_run_args: Vec<String>,
    /// Variables for the container. Other people on this computer can see them in the list of processes.
    pub env: BTreeMap<String, String>,
    /// What can run at all. It filters texts and is no protection against an attack.
    pub policy: ShellPolicy,
    /// The time for each command. `None` is no limit.
    pub timeout: Option<Duration>,
    /// How much of each output is kept.
    pub limits: OutputLimits,
    /// Whether a person must approve each command.
    pub approval: ShellApproval,
    /// Gets each command that runs, for an audit.
    pub on_command: Option<CommandHook>,
    /// The shell in the container: `bash`, or for example `sh` when the image has no `bash`.
    pub shell: String,
    /// The time for one `docker` command that ends a container.
    pub cleanup_time: Duration,
    /// The computer. Only a test needs another one.
    pub host: Arc<dyn Host>,
}

impl DockerShellOptions {
    /// The usual options: no network, nobody as the user, 512 MB, 256 processes, files that nobody can change, 30 seconds, and an approval
    /// for each command.
    pub fn new(docker_binary: impl Into<String>) -> Self {
        Self {
            docker_binary: docker_binary.into(),
            image: "mcr.microsoft.com/azurelinux/base/core:3.0".to_owned(),
            container_name: None,
            mode: ShellMode::default(),
            host_workdir: None,
            workdir: "/workspace".to_owned(),
            mount_readonly: true,
            network: "none".to_owned(),
            memory: "512m".to_owned(),
            pids_limit: 256,
            user: "65534:65534".to_owned(),
            read_only_root: true,
            unsafe_extra_run_args: Vec::new(),
            env: BTreeMap::new(),
            policy: ShellPolicy::new(),
            timeout: Some(Duration::from_secs(30)),
            limits: OutputLimits::default(),
            approval: ShellApproval::Required,
            on_command: None,
            shell: "bash".to_owned(),
            cleanup_time: Duration::from_secs(5),
            host: Arc::new(ThisHost),
        }
    }

    /// Whether commands have the rights of `root` in the container. Its group does not count.
    #[must_use]
    pub fn runs_as_root(&self) -> bool {
        let user = self.user.split(':').next().unwrap_or_default();
        user == "0" || user.eq_ignore_ascii_case("root")
    }
}

impl fmt::Debug for DockerShellOptions {
    /// Without the values of the variables and the additional options: they can have secrets in them.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DockerShellOptions")
            .field("docker_binary", &self.docker_binary)
            .field("image", &self.image)
            .field("mode", &self.mode)
            .field("host_workdir", &self.host_workdir)
            .field("mount_readonly", &self.mount_readonly)
            .field("network", &self.network)
            .field("env", &self.env.keys())
            .field("timeout", &self.timeout)
            .field("approval", &self.approval)
            .finish_non_exhaustive()
    }
}
