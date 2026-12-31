//! The YAML at the start of a `SKILL.md`.

mod blocks;
mod conflicts;
mod fields;
mod metadata;
mod rules;
mod values;

use agent_framework_core::types::Result;
use agent_framework_skills::SkillFrontmatter;

use crate::logs::logs_of;

/// The two ends of a line.
const NEWLINES: [&str; 2] = ["\n", "\r\n"];

fn read(document: &str) -> Result<SkillFrontmatter> {
    SkillFrontmatter::from_document(document, "test.md")
}

/// A document with these lines of YAML.
fn document(fields: &str) -> String {
    format!("---\n{fields}\n---\nBody.")
}

/// Reads the YAML and expects that nothing is in the log.
fn accepted(fields: &str) -> SkillFrontmatter {
    let (frontmatter, logs) = accepted_with_logs(fields);
    assert!(logs.is_empty(), "{logs:?}");
    frontmatter
}

fn accepted_with_logs(fields: &str) -> (SkillFrontmatter, Vec<String>) {
    let (result, logs) = logs_of(|| read(&document(fields)));
    let frontmatter = result.unwrap_or_else(|error| panic!("{fields}: {error}"));
    (frontmatter, logs)
}

/// The text of the error.
fn refused(fields: &str) -> String {
    match read(&document(fields)) {
        Err(error) => error.message().to_owned(),
        Ok(frontmatter) => panic!("{fields}: {frontmatter:?}"),
    }
}

/// The entries of `metadata`.
fn pairs(frontmatter: &SkillFrontmatter) -> Vec<(&str, &str)> {
    let metadata = frontmatter.metadata.as_ref().unwrap();
    let pairs = metadata.iter();
    pairs
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect()
}
