//! The tests that need the real interpreter. `MONTY_PROGRAM` is the path of `monty`, from `cargo install monty-runtime`.

use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::Content;
use agent_framework_monty::{FileMount, MountMode, ResourceLimits};
use tempfile::TempDir;

use super::*;
use crate::common::{files, real};

async fn run_with(options: MontyOptions, code: &str) -> Vec<Content> {
    in_time(execute(&provider(real(), options).tool(), code)).await
}

fn mounted(folder: &TempDir, path: &str, mode: MountMode) -> MontyOptions {
    let mount = FileMount::new(folder.path(), path).unwrap().with_mode(mode);
    MontyOptions {
        file_mounts: vec![mount],
        ..MontyOptions::default()
    }
}

#[tokio::test]
async fn test_type_check_rejects_wrong_argument_type() {
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let typed_add = numbers("typed_add", "Add two ints.", ["First", "Second"], |a, b| {
        CALLS.fetch_add(1, Ordering::SeqCst);
        a + b
    });
    let code = "print(await typed_add(a='not an int', b=3))";
    let contents = run_with(with_tools(vec![typed_add]), code).await;
    let errors = errors(&contents);
    assert_eq!(errors.len(), 1);
    // The text has only the code, so the model sees it.
    let details = errors[0].error_details.as_deref().unwrap();
    assert!(details.contains("invalid-argument-type"), "{details}");
    assert_eq!(CALLS.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn test_read_only_mount_writes_are_rejected_and_not_captured() {
    let folder = TempDir::new().unwrap();
    fs::write(folder.path().join("seed.txt"), "ro-content").unwrap();
    let code = "
import pathlib
print(pathlib.Path('/ro/seed.txt').read_text())
try:
    pathlib.Path('/ro/should-not-exist.txt').write_text('nope')
    print('LEAKED')
except Exception as exc:
    print('write blocked:', type(exc).__name__)
";
    let contents = run_with(mounted(&folder, "/ro", MountMode::ReadOnly), code).await;
    assert_eq!(
        texts(&contents),
        ["ro-content\nwrite blocked: PermissionError\n"]
    );
    assert!(!folder.path().join("should-not-exist.txt").exists());
    assert_eq!(files(&contents).len(), 0);
}

#[tokio::test]
async fn test_overlay_mount_writes_do_not_persist_to_host() {
    let folder = TempDir::new().unwrap();
    let code = "
import pathlib
pathlib.Path('/overlay/scratch.txt').write_text('overlay-only')
print(pathlib.Path('/overlay/scratch.txt').read_text())
";
    let contents = run_with(mounted(&folder, "/overlay", MountMode::Overlay), code).await;
    assert_eq!(texts(&contents), ["overlay-only\n"]);
    assert!(!folder.path().join("scratch.txt").exists());
    assert_eq!(files(&contents).len(), 0);
}

#[tokio::test]
async fn test_resource_limit_short_duration_aborts_long_loop() {
    let options = MontyOptions {
        limits: ResourceLimits {
            max_feed_duration: Some(Duration::from_millis(200)),
            ..ResourceLimits::default()
        },
        ..MontyOptions::default()
    };
    let code = "
total = 0
for i in range(1_000_000_000):
    total += i
print('done', total)
";
    let contents = run_with(options, code).await;
    let errors = errors(&contents);
    let details = errors[0].error_details.as_deref();
    assert_eq!(details, Some("The code ran longer than 0.2 seconds."));
    assert!(!texts(&contents).iter().any(|text| text.contains("done")));
}

#[cfg(unix)]
#[tokio::test]
async fn test_symlinks_inside_workspace_are_not_followed_by_runtime() {
    let folder = TempDir::new().unwrap();
    let workspace = folder.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    let outside = folder.path().join("outside_secret.txt");
    fs::write(&outside, "SECRET_OUTSIDE_WORKSPACE").unwrap();
    std::os::unix::fs::symlink(&outside, workspace.join("leak.txt")).unwrap();
    let options = MontyOptions {
        workspace_root: Some(workspace),
        ..MontyOptions::default()
    };
    let code = "
import pathlib
try:
    print('read:', pathlib.Path('/input/leak.txt').read_text())
except PermissionError as exc:
    print('blocked:', exc)
except Exception as exc:
    print('other:', type(exc).__name__, exc)
";
    let contents = run_with(options, code).await;
    let texts = texts(&contents);
    assert_eq!(texts.len(), 1, "{contents:?}");
    assert!(!texts[0].contains("SECRET_OUTSIDE_WORKSPACE"));
    assert!(texts[0].contains("blocked") || texts[0].contains("other"));
}
