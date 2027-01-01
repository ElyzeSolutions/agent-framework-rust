//! Runs Python code of a test.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{Tool, ToolContext, ToolError};
use agent_framework_tools::code_act::{
    CodeActApproval, CodeActError, CodeActOptions, code_function,
};

/// A real Python of this computer. `LOCAL_CODEACT_PYTHON` chooses another one.
pub fn python() -> &'static Path {
    static PYTHON: OnceLock<PathBuf> = OnceLock::new();
    PYTHON.get_or_init(|| {
        let chosen = std::env::var_os("LOCAL_CODEACT_PYTHON").map(PathBuf::from);
        let search = std::env::var_os("PATH").unwrap_or_default();
        let folders: Vec<_> = std::env::split_paths(&search).collect();
        let names = if cfg!(windows) {
            ["python3.exe", "python.exe"]
        } else {
            ["python3", "python"]
        };
        let found = names
            .iter()
            .flat_map(|name| folders.iter().map(move |folder| folder.join(name)));
        let mut all = chosen.into_iter().chain(found);
        all.find(|path| path.is_absolute() && works(path))
            .expect("these tests need Python 3: put it into PATH, or set LOCAL_CODEACT_PYTHON")
    })
}

fn works(python: &Path) -> bool {
    let mut command = Command::new(python);
    command.arg("--version").stdin(Stdio::null());
    command.output().is_ok_and(|output| output.status.success())
}

/// Options without the check, for a test that starts no Python or that tests something else.
pub fn unchecked() -> CodeActOptions {
    CodeActOptions {
        validation: None,
        approval: CodeActApproval::FromTools,
        ..CodeActOptions::default()
    }
}

pub fn function(options: CodeActOptions) -> Tool {
    code_function(python(), options).unwrap()
}

pub async fn run(tool: &Tool, code: &str) -> Result<Vec<Content>, ToolError> {
    let mut arguments = JsonMap::new();
    arguments.insert("code".to_owned(), code.into());
    tool.invoke(arguments, ToolContext::default()).await
}

/// The texts of a run with the usual options.
pub async fn output(options: CodeActOptions, code: &str) -> String {
    let contents = run(&function(options), code).await;
    let contents = contents.unwrap_or_else(|error| panic!("{code}: {error:?}"));
    texts(&contents)
}

pub fn texts(contents: &[Content]) -> String {
    let texts: Vec<_> = contents.iter().filter_map(Content::as_text).collect();
    texts.join("\n")
}

/// The error of this crate in the failure of a tool.
pub fn cause(error: &ToolError) -> &CodeActError {
    let ToolError::Failed(error) = error else {
        panic!("{error:?}");
    };
    error.downcast_ref().unwrap()
}
