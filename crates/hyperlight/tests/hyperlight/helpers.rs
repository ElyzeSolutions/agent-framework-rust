//! A sandbox that knows the codes of the tests in Python, and helpers for files.

use std::fs::File;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use agent_framework_core::Tool;
use agent_framework_core::types::Content;
use agent_framework_hyperlight::{
    HyperlightCodeActProvider, HyperlightOptions, RunResult, SandboxLimits,
};
use serde_json::json;
use tokio::task::JoinHandle;

use crate::common::fake::Stage;
use crate::common::{Fake, execute, provider, raised, said};

/// Does what the name of the code says.
pub fn usual() -> Fake {
    Fake::new(|stage, code| Ok(play(stage, code)))
}

fn play(stage: &Stage, code: &str) -> RunResult {
    match code {
        "None" => return said(""),
        "ok" => return said("ok\n"),
        "create-output" => {
            stage.write("report.txt", "artifact");
            return said("done\n");
        }
        "compute" => {
            return match stage.call("compute", json!({"a": 20, "b": 22})) {
                Ok(total) => said(format!("{total}\n")),
                Err(error) => raised(format!("{}: {}", error.kind, error.message)),
            };
        }
        "create-sparse-output" => {
            let file = File::create(stage.output().join("sparse.bin")).unwrap();
            file.set_len(2 << 30).unwrap();
        }
        "create-count-output" => {
            for index in 0..3 {
                stage.write(&format!("report-{index}.txt"), "x");
            }
        }
        "create-cumulative-output" => {
            stage.write("first.bin", "abc");
            stage.write("second.bin", "def");
        }
        "create-exact-output" => {
            stage.write("first.bin", "abc");
            stage.write("second.bin", "de");
        }
        "create-memory-output" => {
            stage.write("memory.bin", "data");
        }
        "create-wide-output" => wide(stage.output()),
        "create-deep-output" => deep(stage.output(), 33),
        _ => return raised("sandbox boom"),
    }
    said("guest-finished\n")
}

/// 101 folders.
pub fn wide(folder: &Path) {
    for index in 0..101 {
        std::fs::create_dir(folder.join(format!("directory-{index}"))).unwrap();
    }
}

/// Folders inside of each other.
pub fn deep(folder: &Path, count: usize) {
    let mut path = folder.to_owned();
    path.extend((0..count).map(|index| format!("level-{index}")));
    std::fs::create_dir_all(path).unwrap();
}

/// A provider whose sandbox knows the usual codes.
pub fn idle(options: HyperlightOptions) -> HyperlightCodeActProvider {
    provider(&usual().sandboxes(), options)
}

/// Options with an empty folder as the workspace.
pub fn with_folder(folder: &Path, limits: SandboxLimits) -> HyperlightOptions {
    let mut options = HyperlightOptions {
        workspace_root: Some(folder.to_owned()),
        ..HyperlightOptions::default()
    };
    options.limits.sandbox = limits;
    options
}

/// Runs code in a task of its own.
pub fn start(tool: &Tool, code: &'static str) -> JoinHandle<Vec<Content>> {
    let tool = tool.clone();
    tokio::spawn(async move { execute(&tool, code).await })
}

/// The paths and the bytes of the files.
pub fn files(contents: &[Content]) -> Vec<(&str, Vec<u8>)> {
    use base64::Engine as _;

    let files = contents.iter().filter_map(|content| {
        let path = content.additional_properties.get("path")?.as_str()?;
        let data = content.base64_data().unwrap()?;
        let bytes = base64::engine::general_purpose::STANDARD.decode(data);
        Some((path, bytes.unwrap()))
    });
    files.collect()
}

/// Something that a thread waits for.
#[derive(Clone, Default)]
pub struct Gate(Arc<(Mutex<bool>, Condvar)>);

impl Gate {
    pub fn open(&self) {
        *self.0.0.lock().unwrap() = true;
        self.0.1.notify_all();
    }

    pub fn is_open(&self) -> bool {
        *self.0.0.lock().unwrap()
    }

    /// Blocks the thread.
    pub fn wait(&self) {
        let (is_open, changed) = &*self.0;
        let time = Duration::from_secs(10);
        let wait = changed.wait_timeout_while(is_open.lock().unwrap(), time, |is_open| !*is_open);
        assert!(*wait.unwrap().0, "nobody opened the gate");
    }
}
