//! Skills in files: a folder with a `SKILL.md`, documents and scripts.

mod access;
mod document;
mod resource;
mod scan;
mod script;
mod skill;
mod source;
mod yaml;

use agent_framework_core::types::{Error, ErrorKind, Result};

pub use script::{FileScriptCall, FileSkillScript, SkillScriptRunner};
pub use skill::FileSkill;
pub use source::FileSkillsSource;

/// Runs work with files on a thread that may wait for the disk. The log lines stay with the caller.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let log = tracing::dispatcher::get_default(Clone::clone);
    let span = tracing::Span::current();
    let work = move || tracing::dispatcher::with_default(&log, || span.in_scope(work));
    let result = tokio::task::spawn_blocking(work).await;
    result.unwrap_or_else(|error| {
        let text = "The work with the files of a skill did not end.";
        Err(Error::new(ErrorKind::Other, text).with_source(error))
    })
}
