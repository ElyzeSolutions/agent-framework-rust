//! Finds the entities of a folder.

use std::fs;
use std::path::{Path, PathBuf};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};

use super::{Entity, EntityKind, Variable};

/// What a file says about itself, before somebody uses it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Look {
    /// Agent or workflow.
    pub kind: EntityKind,
    /// The variables of the environment that it reads.
    pub variables: Vec<Variable>,
}

impl Look {
    /// What a file says about itself.
    #[must_use]
    pub fn new(kind: EntityKind, variables: Vec<Variable>) -> Self {
        Self { kind, variables }
    }
}

/// Turns a file of the folder into an entity.
pub trait EntityLoader: Send + Sync {
    /// Reads what kind of file it is. It runs nothing. A file that is no entity gives nothing.
    fn look(&self, file: &Path) -> Option<Look>;

    /// Makes the entity.
    ///
    /// # Errors
    ///
    /// The file cannot be read, or it has a mistake.
    fn load<'a>(&'a self, file: &'a Path) -> BoxFuture<'a, Result<Entity>>;

    /// The names of the variables that the clients of the program read, for example the one with the key of a model. After a
    /// deployment the developer reads that the app needs them.
    fn settings(&self) -> Vec<String> {
        Vec::new()
    }
}

/// The file `.env` for the definitions of a folder: the one in it, or else the one of the folder above.
pub(crate) fn env_file(folder: &Path) -> Option<PathBuf> {
    let nearest = [Some(folder), folder.parent()];
    let mut files = nearest
        .into_iter()
        .flatten()
        .map(|folder| folder.join(".env"));
    files.find(|file| file.is_file())
}

/// An entity that somebody can load.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FoundEntity {
    /// The name of its folder, or of its file without the ending.
    pub id: String,
    /// Agent or workflow. A folder with a file for both is unknown until it is loaded.
    pub kind: EntityKind,
    /// The folder, or the file.
    pub path: PathBuf,
    /// The file to load.
    pub file: PathBuf,
    /// The variables that it reads.
    pub variables: Vec<Variable>,
}

const ENDINGS: [&str; 2] = ["yaml", "yml"];

/// Finds the entities of a folder, in the order of their names:
///
/// - a folder with the file `agent.yaml` or `workflow.yaml`;
/// - a file with the ending `.yaml` or `.yml` that the loader knows.
///
/// A name that begins with `.` or `_` is left out, and so is a link to a place outside of the folder.
///
/// # Errors
///
/// The folder cannot be read.
pub fn find_entities(folder: &Path, loader: &dyn EntityLoader) -> Result<Vec<FoundEntity>> {
    let unreadable = |error| {
        let text = "The folder with the entities cannot be read.";
        Error::new(ErrorKind::Storage, text).with_source(error)
    };
    let root = folder.canonicalize().map_err(unreadable)?;
    let mut found: Vec<FoundEntity> = Vec::new();
    for entry in fs::read_dir(&root).map_err(unreadable)? {
        let path = entry.map_err(unreadable)?.path();
        let Some(path) = inside(&root, &path) else {
            continue;
        };
        found.extend(if path.is_dir() {
            folder_entity(&root, path, loader)
        } else {
            file_entity(path, loader)
        });
    }
    // The folder of an entity wins over a file with the same name.
    found.sort_by_key(|one| (one.id.clone(), one.path == one.file, one.file.clone()));
    found.dedup_by(|later, first| {
        let is_same = later.id == first.id;
        if is_same {
            tracing::warn!(
                entity_id = later.id,
                "two entities have the same name, the first one counts"
            );
        }
        is_same
    });
    Ok(found)
}

/// The real path of a visible file, when it is in the folder.
fn inside(root: &Path, path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    if name.starts_with(['.', '_']) {
        return None;
    }
    let real = path.canonicalize().ok()?;
    if !real.starts_with(root) {
        tracing::warn!(name, "a link to a place outside of the folder is left out");
        return None;
    }
    Some(real)
}

fn folder_entity(root: &Path, path: PathBuf, loader: &dyn EntityLoader) -> Option<FoundEntity> {
    let file = |name: &str| {
        let mut files = ENDINGS
            .iter()
            .map(|ending| path.join(format!("{name}.{ending}")));
        let file = files.find(|file| file.is_file())?;
        inside(root, &file)
    };
    let (agent, workflow) = (file("agent"), file("workflow"));
    let kind = match (&agent, &workflow) {
        (Some(_), Some(_)) => EntityKind::Unknown,
        (Some(_), None) => EntityKind::Agent,
        (None, _) => EntityKind::Workflow,
    };
    let file = agent.or(workflow)?;
    let look = loader.look(&file);
    Some(FoundEntity {
        id: path.file_name()?.to_str()?.to_owned(),
        kind,
        variables: look.map_or_default(|look| look.variables),
        path,
        file,
    })
}

fn file_entity(path: PathBuf, loader: &dyn EntityLoader) -> Option<FoundEntity> {
    let ending = path.extension()?.to_str()?;
    if !ENDINGS.contains(&ending) {
        return None;
    }
    let look = loader.look(&path)?;
    Some(FoundEntity {
        id: path.file_stem()?.to_str()?.to_owned(),
        kind: look.kind,
        variables: look.variables,
        file: path.clone(),
        path,
    })
}
