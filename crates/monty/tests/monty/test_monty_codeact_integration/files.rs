//! Files of a workspace.

use std::fs;
use std::path::Path;

use agent_framework_core::types::Content;
use agent_framework_monty::MontyOptions;
use serde_json::Value;

use crate::common::{errors, execute, files, guest, provider, texts};

/// Runs a program that writes this file, or that does nothing with files.
async fn write(root: &Path, file: Option<(&'static str, &'static str)>) -> Vec<Content> {
    let runtime = guest(move |mut guest| async move {
        if let Some((path, text)) = file {
            fs::write(guest.file(path).await?, text).unwrap();
        }
        guest.print("ran");
        Ok(Value::Null)
    });
    let options = MontyOptions {
        workspace_root: Some(root.to_owned()),
        ..MontyOptions::default()
    };
    let contents = execute(&provider(runtime, options).tool(), "code").await;
    assert!(errors(&contents).is_empty());
    assert_eq!(texts(&contents), ["ran\n"]);
    contents
}

#[tokio::test]
async fn test_workspace_root_reads_seed_files_from_host() {
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("seed.txt"), "hello from host").unwrap();
    let runtime = guest(|mut guest| async move {
        let path = guest.file("/input/seed.txt").await?;
        guest.print(fs::read_to_string(path).unwrap());
        Ok(Value::Null)
    });
    let options = MontyOptions {
        workspace_root: Some(folder.path().to_owned()),
        ..MontyOptions::default()
    };
    let contents = execute(&provider(runtime, options).tool(), "code").await;
    // A file that was there before is no result.
    assert_eq!(texts(&contents), ["hello from host\n"]);
    assert_eq!(contents.len(), 1);
}

#[tokio::test]
async fn test_workspace_root_writes_are_captured_as_content() {
    let folder = tempfile::tempdir().unwrap();
    let file = ("/input/report.txt", "result-payload");
    let contents = write(folder.path(), Some(file)).await;
    let expected = [("/input/report.txt", b"result-payload".to_vec())];
    assert_eq!(files(&contents), expected);
    let text = fs::read_to_string(folder.path().join("report.txt"));
    assert_eq!(text.unwrap(), "result-payload");
}

#[cfg(unix)]
mod links {
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    use super::*;

    /// A workspace with links to a file and to a folder outside of it.
    fn with_links(folder: &Path) -> PathBuf {
        let workspace = folder.join("workspace");
        fs::create_dir(&workspace).unwrap();
        let secret = folder.join("outside_secret.txt");
        fs::write(&secret, "SECRET_OUTSIDE_WORKSPACE").unwrap();
        symlink(&secret, workspace.join("leak.txt")).unwrap();
        let outside = folder.join("outside_dir");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("deep.txt"), "DEEP_SECRET").unwrap();
        symlink(&outside, workspace.join("leak_dir")).unwrap();
        workspace
    }

    #[tokio::test]
    async fn test_post_capture_skips_symlinks_pointing_outside_workspace() {
        let folder = tempfile::tempdir().unwrap();
        let contents = write(&with_links(folder.path()), None).await;
        assert!(files(&contents).is_empty());
    }

    #[tokio::test]
    async fn test_post_capture_still_returns_real_writes_when_symlinks_present() {
        let folder = tempfile::tempdir().unwrap();
        let file = ("/input/report.txt", "legit-output");
        let contents = write(&with_links(folder.path()), Some(file)).await;
        let expected = [("/input/report.txt", b"legit-output".to_vec())];
        assert_eq!(files(&contents), expected);
    }
}
