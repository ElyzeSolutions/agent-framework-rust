//! Writes a file of the provider to this computer.

use std::path::{Path, PathBuf};

use agent_framework_core::types::{Error, Result};
use futures_util::TryStreamExt;
use tokio::fs;
use tokio::io::AsyncWriteExt;

use super::FileDownload;
use crate::extension_of;

/// The longest name that the usual file systems take, in bytes.
const LONGEST_NAME: usize = 255;

impl FileDownload {
    /// Writes the file. In a folder it gets its own name, or `id` when it has none.
    pub(crate) async fn save(self, id: &str, path: &Path) -> Result<PathBuf> {
        save(self, id, path).await
    }
}

async fn save(mut file: FileDownload, id: &str, path: &Path) -> Result<PathBuf> {
    let is_folder =
        path.as_os_str().is_empty() || fs::metadata(path).await.is_ok_and(|found| found.is_dir());
    let path = if is_folder {
        path.join(name_of(&file, id))
    } else {
        path.to_owned()
    };
    // A caller can drop this future while the system makes the file. So the file and its guard come from the same place.
    let open = tokio::task::spawn_blocking(move || {
        // It never changes a file that is there.
        let file = std::fs::File::create_new(&path)?;
        Ok::<_, std::io::Error>((file, Unfinished(Some(path))))
    });
    let (out, unfinished) = open.await.map_err(Error::other)?.map_err(Error::other)?;
    let mut out = fs::File::from_std(out);
    while let Some(part) = file.body.try_next().await? {
        out.write_all(&part).await.map_err(Error::other)?;
    }
    out.flush().await.map_err(Error::other)?;
    Ok(unfinished.done())
}

/// Takes a file away again when its download breaks or is dropped.
struct Unfinished(Option<PathBuf>);

impl Unfinished {
    fn done(mut self) -> PathBuf {
        self.0.take().unwrap_or_default()
    }
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        if let Some(path) = self.0.take()
            && let Err(error) = std::fs::remove_file(path)
        {
            tracing::warn!(kind = ?error.kind(), "A part of a broken download stays on the disk.");
        }
    }
}

/// The provider, or somebody who gave it a file, chose the name. So it must not lead out of the folder.
fn name_of(file: &FileDownload, id: &str) -> String {
    let given = file
        .name
        .as_deref()
        .map(safe)
        .filter(|name| !name.is_empty());
    given.unwrap_or_else(|| {
        let ending = file.media_type.as_deref().and_then(extension_of);
        let ending = ending.map(|ending| format!(".{ending}"));
        format!("{}{}", all_safe(id), ending.unwrap_or_default())
    })
}

/// The part after the last folder, for each system.
fn safe(name: &str) -> String {
    all_safe(name.rsplit(['/', '\\']).next().unwrap_or_default())
}

fn all_safe(name: &str) -> String {
    let change = |letter: char| match letter {
        '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
        letter if letter.is_control() => '_',
        letter => letter,
    };
    let name: String = name.chars().map(change).collect();
    // `.` and `..` are folders, and Windows ignores points and spaces at the end.
    let name = name.trim_end_matches(['.', ' ']).trim_start();
    shortened(name)
}

/// Keeps the ending of a name that is too long.
fn shortened(name: &str) -> String {
    if name.len() <= LONGEST_NAME {
        return name.to_owned();
    }
    let ending = Path::new(name)
        .extension()
        .and_then(|ending| ending.to_str());
    let ending = ending.filter(|ending| ending.len() < 20);
    let ending = ending.map_or_else(String::new, |ending| format!(".{ending}"));
    let mut end = LONGEST_NAME - ending.len();
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{ending}", name.get(..end).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_never_leads_out_of_the_folder() {
        let names = [
            ("report.pdf", "report.pdf"),
            ("/mnt/data/report.pdf", "report.pdf"),
            ("..\\..\\boot.ini", "boot.ini"),
            ("../..", ""),
            ("a/.", ""),
            ("folder/", ""),
            ("C:evil.txt", "C_evil.txt"),
            ("a\0b.txt", "a_b.txt"),
            ("end. . ", "end"),
        ];
        for (given, wanted) in names {
            assert_eq!(safe(given), wanted, "{given:?}");
        }
    }

    #[test]
    fn a_very_long_name_keeps_its_ending() {
        let name = safe(&format!("{}.pdf", "é".repeat(500)));
        assert!(name.len() <= LONGEST_NAME);
        assert_eq!(Path::new(&name).extension(), Some("pdf".as_ref()));
    }
}
