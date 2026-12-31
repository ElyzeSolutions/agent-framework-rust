//! What the newest versions of Microsoft's projects have, and our lists do not.

use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::Path;

use crate::catalog;
use crate::error::Error;
use crate::files;
use crate::sources::{self, Source};
use crate::upstream;

/// So many names of one package are in the text. The count is always complete.
const NAMES: usize = 40;

/// The answer of `parity news`.
pub struct News {
    /// Markdown.
    pub text: String,
    pub found: bool,
}

/// A newer version of a source.
struct Newest {
    /// A tag, or the branch of a project without versions.
    tag: String,
    revision: String,
}

/// Looks for a newer version of each source and compares its tests with our lists.
pub fn read(root: &Path) -> Result<News, Error> {
    let mut text = String::new();
    let mut found = false;
    for source in sources::read(&root.join("parity"))? {
        let (known, name) = (&source.tag, &source.name);
        let newest = newest(root, &source)?;
        if newest.revision == source.revision {
            line(
                &mut text,
                &format!("- `{name}`: `{known}` is the newest version."),
            );
            continue;
        }
        let mut differences = differences(root, &source, &newest)?;
        let Newest { tag, revision } = newest;
        if differences.is_empty() {
            // A branch moves with each change. Only its tests are news.
            if tag == source.tag {
                line(
                    &mut text,
                    &format!("- `{name}`: `{known}` moved, its tests did not change."),
                );
                continue;
            }
            line(&mut differences, "The tests did not change.");
        }
        found = true;
        line(
            &mut text,
            &format!("\n## `{name}`: from `{known}` to `{tag}`\n"),
        );
        line(&mut text, &format!("The new revision is `{revision}`.\n"));
        text.push_str(&differences);
    }
    Ok(News { text, found })
}

fn line(text: &mut String, line: &str) {
    text.push_str(line);
    text.push('\n');
}

/// Asks the repository for its newest version. A tag such as `python-1.29.0` gives the newest tag with the same first part.
fn newest(root: &Path, source: &Source) -> Result<Newest, Error> {
    let kind = if version(&source.tag).is_some() {
        "--tags"
    } else {
        "--heads"
    };
    let output = sources::git(root, &["ls-remote", kind, &source.repository])?;
    let known = version(&source.tag);
    let mut best: Option<(Vec<u64>, Newest)> = None;
    for (revision, name) in output.lines().filter_map(|line| line.split_once('\t')) {
        let name = name
            .trim_start_matches("refs/tags/")
            .trim_start_matches("refs/heads/");
        // A tag with a message has two lines, and the second one names the commit.
        let tag = name.trim_end_matches("^{}");
        let numbers = match (&known, version(tag)) {
            (Some((series, _)), Some((other, numbers))) if other == *series => numbers,
            (None, _) if tag == source.tag => Vec::new(),
            _ => continue,
        };
        if best.as_ref().is_none_or(|(best, _)| numbers >= *best) {
            let newest = Newest {
                tag: tag.to_owned(),
                revision: revision.to_owned(),
            };
            best = Some((numbers, newest));
        }
    }
    let missing = || {
        let (tag, repository) = (&source.tag, &source.repository);
        Error::Upstream(format!("{repository} has nothing like `{tag}`"))
    };
    best.map(|(_, newest)| newest).ok_or_else(missing)
}

/// Splits `python-1.29.0` into `python-` and its numbers. A version before a release, such as `1.30.0b1`, is none.
fn version(tag: &str) -> Option<(&str, Vec<u64>)> {
    let at = tag.find(|letter: char| letter.is_ascii_digit())?;
    let (series, numbers) = tag.split_at_checked(at)?;
    let numbers: Result<Vec<u64>, _> = numbers.split('.').map(str::parse).collect();
    numbers.ok().map(|numbers| (series, numbers))
}

/// Compares the tests of the new version with our lists. The text is empty when nothing changed.
fn differences(root: &Path, source: &Source, newest: &Newest) -> Result<String, Error> {
    let known_revision = &source.revision;
    let source = Source {
        tag: newest.tag.clone(),
        revision: newest.revision.clone(),
        ..source.clone()
    };
    let clone = sources::cache(root).join(format!("{}-news", source.name));
    sources::download(&source, &clone)?;
    let mut text = String::new();
    for package in &source.packages {
        if !clone.join(source.below(package)).is_dir() {
            line(&mut text, &format!("- **`{package}`** is gone."));
            continue;
        }
        let list = root
            .join("parity")
            .join(catalog::catalog_file(&source, package));
        let known = files::read(&list)?;
        let known: BTreeSet<&str> = known.lines().collect();
        let read = upstream::read(&source, &clone, package)?;
        let tests: BTreeSet<&str> = read.tests.iter().map(String::as_str).collect();
        let added: Vec<&str> = tests.difference(&known).copied().collect();
        let removed: Vec<&str> = known.difference(&tests).copied().collect();
        if added.is_empty() && removed.is_empty() && read.problems.is_empty() {
            continue;
        }
        let counts = format!("{} new, {} gone", added.len(), removed.len());
        line(&mut text, &format!("- **`{package}`**: {counts}"));
        names(&mut text, "new", &added);
        names(&mut text, "gone", &removed);
        let problems: Vec<&str> = read.problems.iter().map(String::as_str).collect();
        names(&mut text, "to decide", &problems);
    }
    for package in new_folders(&source, known_revision, &clone)? {
        line(&mut text, &format!("- **`{package}`** is a new folder."));
    }
    Ok(text)
}

fn names(text: &mut String, what: &str, names: &[&str]) {
    for name in names.iter().take(NAMES) {
        let name = name.replace('`', "'");
        line(text, &format!("  - {what}: `{name}`"));
    }
    if let Some(more) = names.len().checked_sub(NAMES).filter(|more| *more > 0) {
        let _ = writeln!(text, "  - {what}: {more} more");
    }
}

/// The folders beside our packages that the known version does not have.
fn new_folders(source: &Source, known: &str, clone: &Path) -> Result<Vec<String>, Error> {
    let fetch = ["fetch", "--quiet", "--depth=1", "--filter=blob:none"];
    sources::git(clone, &[&fetch[..], &["origin", known]].concat())?;
    let folders = |revision: &str| -> Result<BTreeSet<String>, Error> {
        let folder = format!("{revision}:{}", source.folder);
        let output = sources::git(clone, &["ls-tree", "-d", "--name-only", &folder])?;
        Ok(output.lines().map(str::to_owned).collect())
    };
    let old = folders(known)?;
    Ok(folders("HEAD")?.difference(&old).cloned().collect())
}
