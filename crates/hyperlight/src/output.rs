//! The files that the code gives back.

use std::path::Path;
use std::thread::sleep;
use std::time::Duration;

use agent_framework_core::types::Content;
use agent_framework_tools::sandbox::{FileRead, WalkLimits, WalkProblem, read_found, walk};

use super::{OUTPUT_PATH, SandboxLimits};

const MOST_DEPTH: usize = 32;
/// How often and how long to wait for files that appear late.
const TRIES: usize = 10;
const PAUSE: Duration = Duration::from_millis(100);

/// How many files and folders are looked at: ten for each file that can come back, but at least 100 and at most 10 000.
pub(super) fn most_entries(limits: &SandboxLimits) -> usize {
    limits
        .max_output_files
        .saturating_mul(10)
        .clamp(100, 10_000)
}

/// Reads the files below `folder` as contents with their `path`. Links are left out. It blocks the thread.
///
/// # Errors
///
/// The files are over a limit. The text is for the model, and it has no path of this computer.
pub fn collect(folder: &Path, limits: &SandboxLimits) -> Result<Vec<Content>, String> {
    let walk_limits = WalkLimits {
        entries: most_entries(limits),
        depth: MOST_DEPTH,
    };
    let found = walk(folder, walk_limits);
    if found.files.len() > limits.max_output_files {
        return Err(format!(
            "Sandbox exceeded the output file count limit of {} while enumerating candidates.",
            limits.max_output_files
        ));
    }
    match found.problem {
        None => {}
        Some(WalkProblem::Entries) => {
            let most = walk_limits.entries;
            return Err(format!(
                "Sandbox output exceeded the traversal entry limit of {most}."
            ));
        }
        Some(WalkProblem::Depth) => {
            return Err(format!(
                "Sandbox output exceeded the nesting depth limit of {MOST_DEPTH}."
            ));
        }
        Some(WalkProblem::Unreadable) => {
            return Err("Could not enumerate output directory safely.".to_owned());
        }
    }
    let mut contents = Vec::new();
    let mut left = limits.max_output_total_bytes;
    for file in &found.files {
        let path = format!("{OUTPUT_PATH}/{}", file.name());
        let shown: String = path.chars().take(200).collect();
        let most = limits.max_output_file_bytes;
        if file.size() > most {
            return Err(format!(
                "Output file '{shown}' exceeds the {most}-byte per-file output limit."
            ));
        }
        if file.size() > left {
            return Err(format!(
                "Output files exceed the {}-byte cumulative output limit.",
                limits.max_output_total_bytes
            ));
        }
        left -= file.size();
        match read_found(folder, file, file.size()) {
            FileRead::Bytes(bytes) => {
                let content = Content::data(bytes, file.media_type());
                contents.push(content.with_property("path", path));
            }
            FileRead::TooLarge => {
                return Err(format!(
                    "Output file '{shown}' grew while it was being read."
                ));
            }
            FileRead::Gone => {}
        }
    }
    Ok(contents)
}

/// The same, but it waits for a moment when there is no file yet.
pub(super) fn collect_late(folder: &Path, limits: &SandboxLimits) -> Result<Vec<Content>, String> {
    for _ in 1..TRIES {
        let contents = collect(folder, limits)?;
        if !contents.is_empty() {
            return Ok(contents);
        }
        sleep(PAUSE);
    }
    collect(folder, limits)
}
