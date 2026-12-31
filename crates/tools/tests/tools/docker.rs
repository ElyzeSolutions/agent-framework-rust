//! A program that stands in for `docker`, so no test needs a container.

use std::path::{Path, PathBuf};
use std::time::Duration;

use agent_framework_tools::shell::{DockerShellOptions, DockerShellTool, ShellApproval, ShellMode};
use tempfile::TempDir;

pub struct Docker(TempDir);

impl Docker {
    pub fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        // A link and no copy: Linux does not start a file that another thread just wrote.
        let program = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/tools/docker.sh");
        std::os::unix::fs::symlink(program, folder.path().join("docker")).unwrap();
        Self(folder)
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    pub fn binary(&self) -> String {
        self.file("docker").to_str().unwrap().to_owned()
    }

    /// Changes what the program does, see `docker.sh`.
    pub fn set(&self, name: &str, text: &str) {
        std::fs::write(self.file(name), text).unwrap();
    }

    pub fn persistent(&self) -> DockerShellOptions {
        DockerShellOptions {
            shell: "sh".to_owned(),
            approval: ShellApproval::NotRequired,
            cleanup_time: Duration::from_secs(5),
            ..DockerShellOptions::new(self.binary())
        }
    }

    pub fn stateless(&self) -> DockerShellOptions {
        DockerShellOptions {
            mode: ShellMode::Stateless,
            ..self.persistent()
        }
    }

    /// The arguments of each call, without the program.
    pub fn calls(&self) -> Vec<Vec<String>> {
        let text = std::fs::read_to_string(self.file("calls")).unwrap_or_default();
        let calls = text.split_terminator('\u{1e}');
        let arguments = |call: &str| call.split_terminator('\u{1f}').map(str::to_owned).collect();
        calls.map(arguments).collect()
    }

    /// The first argument of each call.
    pub fn commands(&self) -> Vec<String> {
        self.calls()
            .into_iter()
            .map(|mut call| call.remove(0))
            .collect()
    }

    /// How many containers run.
    pub fn containers(&self) -> usize {
        let files = std::fs::read_dir(self.0.path()).unwrap();
        let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
        names.filter(|name| name.starts_with("container-")).count()
    }
}

pub fn tool(options: DockerShellOptions) -> std::sync::Arc<DockerShellTool> {
    std::sync::Arc::new(DockerShellTool::new(options).unwrap())
}
