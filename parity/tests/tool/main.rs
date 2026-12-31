//! Runs the tool on small made-up projects.

#![expect(
    clippy::expect_used,
    reason = "clippy.toml allows it in tests, but not in the helpers of a test target"
)]

mod catalog;
mod compare;
mod conditions;
mod log_lines;
mod news;
mod wrappers;

use std::fs;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

/// A folder with the files of a made-up repository.
struct Repository {
    folder: TempDir,
}

impl Repository {
    fn new() -> Self {
        let folder = tempfile::tempdir().expect("a folder");
        Self { folder }
    }

    fn path(&self) -> &Path {
        self.folder.path()
    }

    fn write(&self, file: &str, text: &str) {
        let path = self.path().join(file);
        fs::create_dir_all(path.parent().expect("a parent")).expect("the folder of the file");
        fs::write(path, text).expect("the file");
    }

    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.path().join(file)).expect("the file")
    }

    /// Returns the exit code, the output and the errors.
    fn parity(&self, arguments: &[&str]) -> (i32, String, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_parity"))
            .args(arguments)
            .arg("--root")
            .arg(self.path())
            .output()
            .expect("the tool starts");
        let text = |bytes| String::from_utf8(bytes).expect("UTF-8");
        (
            output.status.code().expect("an exit code"),
            text(output.stdout),
            text(output.stderr),
        )
    }
}
