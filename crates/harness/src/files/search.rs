//! Finds lines in files.

use agent_framework_core::telemetry::{log_private, log_text};
use std::io;
use std::time::{Duration, Instant};

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Deserializer, Serialize};

use super::FileStore;
use super::error::{FileError, FileResult};
use super::glob::{self, Glob};
use super::lines::{split_lines, without_end};
use super::path::{is_exact, join, normal_directory};
use crate::work::blocking;

/// The most letters of a pattern.
const LONGEST_PATTERN: usize = 256;
/// The letters of the snippet on each side of the first match.
const AROUND: usize = 50;

/// How much a search can use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchLimits {
    /// The time for the whole search, with the reads.
    pub time: Duration,
    /// The bytes of text that wait for a scan. So a search of many files does not hold all of them.
    pub batch_bytes: usize,
    /// The number of files that wait for a scan.
    pub batch_files: usize,
}

impl Default for SearchLimits {
    fn default() -> Self {
        Self {
            time: Duration::from_secs(10),
            batch_bytes: 4_000_000,
            batch_files: 10_000,
        }
    }
}

/// What to search, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FileQuery {
    /// The directory. An empty text is the root of the store.
    pub directory: String,
    /// The regular expression. It does not see the difference between small and large letters.
    pub pattern: String,
    /// Only files with such a path, for example `*.md` or `reports/*`. The path is relative to the directory, and `*` also stands
    /// for `/`.
    pub glob: Option<String>,
    /// Also files in the directories below.
    pub is_recursive: bool,
    /// How much the search can use.
    pub limits: SearchLimits,
}

impl FileQuery {
    /// A search for a pattern in the files of one directory.
    pub fn new(directory: impl Into<String>, pattern: impl Into<String>) -> Self {
        Self {
            directory: directory.into(),
            pattern: pattern.into(),
            glob: None,
            is_recursive: false,
            limits: SearchLimits::default(),
        }
    }

    /// Searches only files with such a path.
    #[must_use]
    pub fn with_glob(mut self, glob: impl Into<String>) -> Self {
        self.glob = Some(glob.into());
        self
    }

    /// Searches also the directories below.
    #[must_use]
    pub fn recursive(mut self) -> Self {
        self.is_recursive = true;
        self
    }

    /// Sets how much the search can use.
    #[must_use]
    pub fn with_limits(mut self, limits: SearchLimits) -> Self {
        self.limits = limits;
        self
    }

    pub(super) fn glob(&self) -> Option<Glob> {
        Glob::new(self.glob.as_deref())
    }
}

/// A line that matches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FileMatch {
    /// The number of the line in [`split_lines`](super::split_lines). The first line is 1.
    #[serde(deserialize_with = "positive")]
    pub line_number: usize,
    /// The line with its line end, so it can go back into the file.
    pub line: String,
}

impl FileMatch {
    /// A line that matches. The first line has the number 1.
    #[must_use]
    pub fn new(line_number: usize, line: impl Into<String>) -> Self {
        Self {
            line_number,
            line: line.into(),
        }
    }
}

fn positive<'de, D: Deserializer<'de>>(deserializer: D) -> Result<usize, D::Error> {
    match usize::deserialize(deserializer)? {
        0 => Err(serde::de::Error::custom(
            "line_number must be a positive integer.",
        )),
        number => Ok(number),
    }
}

/// The matches in one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FileSearchResult {
    /// The path of the file.
    #[serde(default)]
    pub file_name: String,
    /// The text around the first match.
    #[serde(default)]
    pub snippet: String,
    /// The lines that match.
    #[serde(default)]
    pub matching_lines: Vec<FileMatch>,
}

impl FileSearchResult {
    /// The matches in this file.
    #[must_use]
    pub fn new(
        file_name: impl Into<String>,
        snippet: impl Into<String>,
        matching_lines: Vec<FileMatch>,
    ) -> Self {
        Self {
            file_name: file_name.into(),
            snippet: snippet.into(),
            matching_lines,
        }
    }
}

/// A pattern of a model, with a time limit.
///
/// The time grows with the length of the text only, whatever the pattern is. So the pattern cannot look ahead, look back or name an
/// earlier group. A pattern that would need too much memory is an error.
///
/// The scan looks at the clock between two lines. A line of many megabytes can so hold its thread some seconds longer than the limit,
/// but the caller gets the error in time.
#[derive(Debug, Clone)]
pub struct SearchPattern {
    regex: Regex,
    limit: Duration,
    /// None: no clock can show the end, so there is none.
    end: Option<Instant>,
}

impl SearchPattern {
    /// Reads a pattern. The time starts now.
    ///
    /// # Errors
    ///
    /// The pattern has more than 256 letters, or it is not a regular expression.
    pub fn new(pattern: &str, limit: Duration) -> Result<Self, FileError> {
        let length = pattern.chars().count();
        if length > LONGEST_PATTERN {
            return Err(FileError::Refused(format!(
                "Regex pattern is too long ({length} characters). Maximum supported length is {LONGEST_PATTERN} characters."
            )));
        }
        let regex = RegexBuilder::new(pattern).case_insensitive(true).build();
        Ok(Self {
            regex: regex.map_err(|error| FileError::InvalidPattern(error.to_string()))?,
            limit,
            end: Instant::now().checked_add(limit),
        })
    }

    /// The lines of a text that match. The pattern sees a line without its line end, so `$` is the end of its text.
    ///
    /// # Errors
    ///
    /// The time is over.
    pub fn scan(&self, file_name: &str, text: &str) -> Result<Option<FileSearchResult>, FileError> {
        let mut snippet = None;
        let mut matching_lines = Vec::new();
        let mut start = 0;
        for (place, line) in split_lines(text).enumerate() {
            if self.end.is_some_and(|end| Instant::now() >= end) {
                return Err(timed_out(self.limit));
            }
            if let Some(found) = self.regex.find(without_end(line)) {
                snippet.get_or_insert_with(|| around(text, start + found.start(), found.len()));
                matching_lines.push(FileMatch {
                    line_number: place + 1,
                    line: line.to_owned(),
                });
            }
            start += line.len();
        }
        Ok(snippet.map(|snippet| FileSearchResult {
            file_name: file_name.to_owned(),
            snippet: snippet.to_owned(),
            matching_lines,
        }))
    }
}

/// A part of the text with some letters before and after it.
fn around(text: &str, start: usize, length: usize) -> &str {
    let (before, rest) = text.split_at_checked(start).unwrap_or(("", text));
    let first = before.char_indices().rev().take(AROUND).last();
    let first = first.map_or(start, |(place, _)| place);
    let after = rest.get(length..).unwrap_or_default();
    let last = after.char_indices().nth(AROUND);
    let last = last.map_or(text.len(), |(place, _)| start + length + place);
    text.get(first..last).unwrap_or_default()
}

pub(super) fn timed_out(limit: Duration) -> FileError {
    FileError::TimedOut(format!(
        "Search did not complete within {} seconds. The bound covers the whole search, so the store is too slow to read this many \
         files in time. Narrow the pattern, or search a smaller directory.",
        limit.as_secs_f64()
    ))
}

/// The search for stores without one of their own.
pub(super) async fn run<S: FileStore + ?Sized>(
    store: &S,
    query: &FileQuery,
) -> FileResult<Vec<FileSearchResult>> {
    let limit = query.limits.time;
    let query = FileQuery {
        directory: normal_directory(&query.directory)?,
        ..query.clone()
    };
    let search = tokio::time::timeout(limit, scan_files(store, &query));
    search.await.unwrap_or_else(|_| Err(timed_out(limit)))
}

async fn scan_files<S: FileStore + ?Sized>(
    store: &S,
    query: &FileQuery,
) -> FileResult<Vec<FileSearchResult>> {
    let (text, limit) = (query.pattern.clone(), query.limits.time);
    let pattern = away(move || SearchPattern::new(&text, limit)).await?;
    let names = store.find_candidates(query).await?;
    let glob = query.glob();
    let mut results = Vec::new();
    let mut batch = Vec::new();
    let mut batch_bytes = 0;
    let mut skipped = 0_usize;
    for name in names {
        // A store can name too many files. That must not change what the caller asked for.
        let is_in_scope = query.is_recursive || !name.contains('/');
        if !is_in_scope || !glob::takes(glob.as_ref(), &name) {
            continue;
        }
        let path = join(&query.directory, &name);
        if !is_exact(&path) {
            skipped += 1;
            continue;
        }
        let text = match store.read(&path).await {
            Ok(Some(text)) => text,
            // Somebody removed it since then.
            Ok(None) => continue,
            // One bad file must not stop the search. It can be a link too, that came after the walk.
            Err(error) => {
                tracing::warn!(
                    "Skipping unreadable file during search: {}: {}",
                    log_private(&name),
                    log_text(&error)
                );
                skipped += 1;
                continue;
            }
        };
        batch_bytes += text.len();
        batch.push((name, text));
        if batch_bytes >= query.limits.batch_bytes || batch.len() >= query.limits.batch_files {
            results.extend(scan_batch(std::mem::take(&mut batch), &pattern).await?);
            batch_bytes = 0;
        }
    }
    if !batch.is_empty() {
        results.extend(scan_batch(batch, &pattern).await?);
    }
    if skipped > 0 {
        let matched = results.len();
        // Safe in a log: `skipped` and `matched` are numbers.
        tracing::info!("Search skipped {skipped} unreadable file(s) (matched {matched}).");
    }
    Ok(results)
}

/// Scans some files on another thread, so a long text does not stop other work.
async fn scan_batch(
    batch: Vec<(String, String)>,
    pattern: &SearchPattern,
) -> FileResult<Vec<FileSearchResult>> {
    tracing::trace!("Scanning {} file(s).", batch.len());
    let pattern = pattern.clone();
    let scan = move || {
        let found = batch
            .iter()
            .map(|(name, text)| pattern.scan(name, text))
            .filter_map(Result::transpose);
        found.collect()
    };
    away(scan).await
}

/// Work on another thread.
pub(super) async fn away<T: Send + 'static>(
    work: impl FnOnce() -> FileResult<T> + Send + 'static,
) -> FileResult<T> {
    blocking(work).await.map_err(io::Error::other)?
}
