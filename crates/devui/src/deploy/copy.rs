//! Copies the folder of an entity for the build of its image. Files with secrets stay behind.
//!
//! A file `.dockerignore` is not enough: the developer can have an own one, and the cloud gets the whole folder before it reads it.

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use agent_framework_core::types::{Error, ErrorKind, Result};
use uuid::Uuid;

/// Names with secrets, and the history of the source, which can have old ones. Large and small letters are the same.
const NAMES: [&str; 20] = [
    ".git",
    ".hg",
    ".svn",
    ".ssh",
    ".gnupg",
    ".aws",
    ".azure",
    ".kube",
    ".docker",
    ".netrc",
    "_netrc",
    ".npmrc",
    ".pypirc",
    ".pgpass",
    ".git-credentials",
    ".htpasswd",
    "credentials.json",
    "id_rsa",
    "id_ecdsa",
    "id_ed25519",
];
const STARTS: [&str; 1] = [".env"];
const ENDINGS: [&str; 10] = [
    ".env",
    ".pem",
    ".key",
    ".pfx",
    ".p12",
    ".jks",
    ".keystore",
    ".ppk",
    ".kdbx",
    ".p8",
];
/// The larger file is no key.
const LARGEST_KEY: u64 = 256 * 1024;

/// A folder of its own for one build. It goes away with this value.
#[derive(Debug)]
pub(super) struct BuildFolder {
    path: PathBuf,
    /// The files that are not in it, as paths from the folder of the entity.
    pub left_out: Vec<String>,
}

impl Drop for BuildFolder {
    fn drop(&mut self) {
        if fs::remove_dir_all(&self.path).is_err() {
            tracing::warn!("the folder of a deployment cannot be deleted");
        }
    }
}

fn failed(error: std::io::Error) -> Error {
    let text = "The folder of the entity cannot be copied for the image.";
    Error::new(ErrorKind::Storage, text).with_source(error)
}

fn is_secret_name(name: &str) -> bool {
    let name = name.to_lowercase();
    NAMES.contains(&name.as_str())
        || STARTS.iter().any(|start| name.starts_with(start))
        || ENDINGS.iter().any(|ending| name.ends_with(ending))
}

fn is_secret_path(path: &Path) -> bool {
    let mut names = path.components();
    names.any(|name| is_secret_name(&name.as_os_str().to_string_lossy()))
}

/// A private key can have any name. Its first line says what the file is.
fn is_key(file: &Path) -> std::io::Result<bool> {
    let mut file = fs::File::open(file)?;
    if file.metadata()?.len() > LARGEST_KEY {
        return Ok(false);
    }
    let mut bytes = Vec::new();
    file.by_ref().take(LARGEST_KEY).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    let is_block = text.starts_with("-----BEGIN ") && text.contains("PRIVATE KEY");
    Ok(is_block || text.starts_with("PuTTY-User-Key-File"))
}

impl BuildFolder {
    /// Copies the folder. A link counts only when it leads to a file of the folder that is no secret.
    pub(super) fn copy(from: &Path) -> Result<Self> {
        let from = from.canonicalize().map_err(failed)?;
        let path = std::env::temp_dir().join(format!("devui-{}", Uuid::new_v4().simple()));
        create_private(&path).map_err(failed)?;
        let mut made = Self {
            path,
            left_out: Vec::new(),
        };
        made.fill(&from).map_err(failed)?;
        made.left_out.sort_unstable();
        Ok(made)
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    fn fill(&mut self, from: &Path) -> std::io::Result<()> {
        // The folders whose content is still to do, as paths from the first one.
        let mut open = vec![PathBuf::new()];
        while let Some(folder) = open.pop() {
            for entry in fs::read_dir(from.join(&folder))? {
                let entry = entry?;
                let place = folder.join(entry.file_name());
                let kind = entry.file_type()?;
                let is_out = is_secret_path(&place);
                if kind.is_dir() && !is_out {
                    fs::create_dir(self.path.join(&place))?;
                    open.push(place);
                } else if !is_out && let Some(file) = file_of(from, &entry.path())? {
                    fs::copy(file, self.path.join(&place))?;
                } else {
                    self.left_out.push(place.to_string_lossy().into_owned());
                }
            }
        }
        Ok(())
    }
}

/// The real file at this place, when the image may have it.
fn file_of(root: &Path, place: &Path) -> std::io::Result<Option<PathBuf>> {
    // A link to nothing is no reason to stop.
    let Ok(real) = place.canonicalize() else {
        return Ok(None);
    };
    let Ok(inside) = real.strip_prefix(root) else {
        return Ok(None);
    };
    let is_open = real.is_file() && !is_secret_path(inside) && !is_key(&real)?;
    Ok(is_open.then_some(real))
}

/// Only this person can read the folder.
fn create_private(path: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}
