//! The copy of the files that the code can read.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use agent_framework_tools::sandbox::{
    FileRead, FoundFile, WalkLimits, WalkProblem, read_found, walk,
};

use super::{FileMount, HyperlightError};

/// How much of the files for the code is looked at.
const WALK: WalkLimits = WalkLimits {
    entries: 200_000,
    depth: 64,
};

/// The files of one mount, or of the workspace.
#[derive(Debug, Clone)]
struct Source {
    root: PathBuf,
    /// Below `/input`. The workspace has an empty one.
    place: String,
    /// The mount is this one file and no folder.
    is_file: bool,
    files: Vec<FoundFile>,
    folders: Vec<String>,
}

/// The state of a file. When it changes, the code needs a new copy.
type State = (String, u64, Option<SystemTime>);

/// All files for the code, as they were at one moment. There are no links in them.
#[derive(Debug, Clone, Default)]
pub struct Input(Vec<Source>);

/// Two of them are the same when their files most probably are.
impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len()
            && self.0.iter().zip(&other.0).all(|(one, other)| {
                (&one.root, &one.place, &one.folders) == (&other.root, &other.place, &other.folders)
                    && one.states().eq(other.states())
            })
    }
}

impl Source {
    fn states(&self) -> impl Iterator<Item = State> {
        self.files.iter().map(|file| {
            let (size, changed) = file.state();
            (file.name().to_owned(), size, changed)
        })
    }
}

impl Input {
    /// Looks at the workspace and the mounts. It blocks the thread.
    ///
    /// # Errors
    ///
    /// There is a link, there are too many files or bytes, or something cannot be read. A link could show the code a file that nobody meant.
    pub fn scan(
        workspace: Option<&Path>,
        mounts: &[FileMount],
        most_bytes: u64,
    ) -> Result<Self, HyperlightError> {
        let workspace = workspace.map(|root| (root, ""));
        let mounts = mounts
            .iter()
            .map(|mount| (mount.host_path(), mount.place()));
        // A file that is mounted into a mounted folder comes later, so it wins in any order of the options.
        let mut sources: Vec<_> = workspace.into_iter().chain(mounts).collect();
        sources.sort_by_key(|(_, place)| *place);
        let sources = sources.into_iter().map(|(root, place)| scan(root, place));
        let sources = sources.collect::<Result<Vec<_>, _>>()?;
        let files = sources.iter().flat_map(|source| &source.files);
        let bytes = files.fold(0_u64, |all, file| all.saturating_add(file.size()));
        if bytes > most_bytes {
            let text = format!(
                "The files for the Hyperlight sandbox have {bytes} bytes, and the limit is {most_bytes}."
            );
            return Err(HyperlightError::Input(text));
        }
        Ok(Self(sources))
    }

    /// Copies the files into an empty folder. It blocks the thread.
    ///
    /// # Errors
    ///
    /// A file changed since [`Input::scan`], or the disk refused something.
    pub fn copy_to(&self, folder: &Path) -> Result<(), HyperlightError> {
        for source in &self.0 {
            let target = folder.join(&source.place);
            let failed = |path: &Path| {
                let path = path.display();
                let text = format!("Could not copy Hyperlight sandbox input path: {path}");
                move |error: io::Error| HyperlightError::Input(format!("{text}: {error}"))
            };
            if !source.is_file {
                fs::create_dir_all(&target).map_err(failed(&source.root))?;
            }
            for name in &source.folders {
                fs::create_dir_all(target.join(name)).map_err(failed(&source.root.join(name)))?;
            }
            for file in &source.files {
                let from = source.root.join(file.name());
                let to = if source.is_file {
                    target.clone()
                } else {
                    target.join(file.name())
                };
                let FileRead::Bytes(bytes) = read_found(&source.root, file, file.size()) else {
                    let from = from.display();
                    let text = format!(
                        "Hyperlight sandbox input path changed while it was copied: {from}"
                    );
                    return Err(HyperlightError::Input(text));
                };
                let parent = to.parent().unwrap_or(folder);
                fs::create_dir_all(parent).map_err(failed(&from))?;
                fs::write(&to, bytes).map_err(failed(&from))?;
            }
        }
        Ok(())
    }
}

fn scan(root: &Path, place: &str) -> Result<Source, HyperlightError> {
    let refused = |text: &str, path: &Path| {
        Err(HyperlightError::Input(format!(
            "{text}: {}",
            path.display()
        )))
    };
    let unreadable = "Could not inspect Hyperlight sandbox input directory";
    // The path had no link when the program gave it, but this can change.
    let link = "Refusing to stage linked or reparse-point path for Hyperlight sandbox input";
    if !root.is_dir() {
        let name = root.file_name().and_then(|name| name.to_str());
        let (Some(parent), Some(name)) = (root.parent(), name) else {
            return refused(unreadable, root);
        };
        let Some(file) = FoundFile::at(parent, name) else {
            return refused("Could not inspect Hyperlight sandbox input path", root);
        };
        return Ok(Source {
            root: parent.to_owned(),
            place: place.to_owned(),
            is_file: true,
            files: vec![file],
            folders: Vec::new(),
        });
    }
    if root.is_symlink() {
        return refused(link, root);
    }
    let found = walk(root, WALK);
    if let Some(name) = found.link {
        return refused(link, &root.join(name));
    }
    match found.problem {
        None => {}
        Some(WalkProblem::Unreadable) => return refused(unreadable, root),
        Some(WalkProblem::Entries | WalkProblem::Depth) => {
            let text = "Hyperlight sandbox input has too many files, or folders that are too deep";
            return refused(text, root);
        }
    }
    let mut folders = found.folders;
    folders.sort_unstable();
    Ok(Source {
        root: root.to_owned(),
        place: place.to_owned(),
        is_file: false,
        files: found.files,
        folders,
    })
}
