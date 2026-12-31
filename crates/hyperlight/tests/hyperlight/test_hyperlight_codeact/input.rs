//! The files for the code.

use std::fs;
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;

use agent_framework_hyperlight::parts::Input;
use agent_framework_hyperlight::{FileMount, HyperlightOptions};
use tempfile::TempDir;

use crate::common::{execute, provider, texts};
use crate::helpers::usual;

const MOST: u64 = 1_000_000;

/// A folder with an empty workspace and an empty input.
struct Place {
    _base: TempDir,
    root: PathBuf,
    workspace: PathBuf,
    input: PathBuf,
}

fn place() -> Place {
    let base = tempfile::tempdir().unwrap();
    let root = base.path().canonicalize().unwrap();
    let (workspace, input) = (root.join("workspace"), root.join("input"));
    fs::create_dir(&workspace).unwrap();
    fs::create_dir(&input).unwrap();
    Place {
        _base: base,
        root,
        workspace,
        input,
    }
}

#[tokio::test]
async fn test_execute_code_tool_populates_input_dir_with_workspace_and_file_mounts() {
    let place = place();
    fs::write(place.workspace.join("notes.txt"), "workspace note").unwrap();
    let mounted = place.root.join("mounted.txt");
    fs::write(&mounted, "hello from mount").unwrap();
    let fake = usual();
    let options = HyperlightOptions {
        workspace_root: Some(place.workspace.clone()),
        file_mounts: vec![FileMount::new(&mounted, "data/input.txt").unwrap()],
        ..HyperlightOptions::default()
    };
    let sandboxes = fake.sandboxes();
    let contents = execute(&provider(&sandboxes, options).tool(), "create-output").await;
    assert_eq!(texts(&contents), ["done\n"]);
    let input = fake.setups()[0].input.clone().unwrap();
    let read = |name: &str| fs::read_to_string(input.join(name)).unwrap();
    assert_eq!(read("notes.txt"), "workspace note");
    assert_eq!(read("data/input.txt"), "hello from mount");
}

#[test]
fn test_resolve_contained_path_reports_runtime_resolve_failures() {
    let place = place();
    let gone = place.root.join("candidate.txt");
    fs::write(&gone, "content").unwrap();
    let mount = FileMount::new(&gone, "candidate.txt").unwrap();
    fs::remove_file(&gone).unwrap();
    let error = Input::scan(None, &[mount], MOST).unwrap_err().to_string();
    assert!(error.contains("Could not inspect Hyperlight sandbox input path"));
    assert!(error.contains(gone.to_str().unwrap()));

    // A file that changes after the look at it is also an error.
    let file = place.workspace.join("candidate.txt");
    fs::write(&file, "content").unwrap();
    let input = Input::scan(Some(&place.workspace), &[], MOST).unwrap();
    fs::remove_file(&file).unwrap();
    let error = input.copy_to(&place.input).unwrap_err().to_string();
    assert!(error.contains("changed while it was copied"), "{error}");
}

/// The workspace has a link, so nothing is copied.
#[cfg(unix)]
fn refuses(place: &Place, link: &str) {
    let error = Input::scan(Some(&place.workspace), &[], MOST).unwrap_err();
    let error = error.to_string();
    let text = "Refusing to stage linked or reparse-point path";
    assert!(error.contains(text) && error.contains(link), "{error}");
}

#[cfg(unix)]
fn link(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(unix)]
#[test]
fn test_populate_input_dir_rejects_symlink_to_file_outside_workspace() {
    let place = place();
    let outside = place.root.join("outside.txt");
    fs::write(&outside, "outside-content").unwrap();
    fs::write(place.workspace.join("real.txt"), "real-content").unwrap();
    link(&outside, &place.workspace.join("link.txt"));
    refuses(&place, "link.txt");
}

#[cfg(unix)]
#[test]
fn test_populate_input_dir_rejects_symlinked_directory_outside_workspace() {
    let place = place();
    let outside = place.root.join("outside_dir");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("deep.txt"), "deep-content").unwrap();
    link(&outside, &place.workspace.join("linked_dir"));
    refuses(&place, "linked_dir");
}

#[cfg(unix)]
#[test]
fn test_populate_input_dir_rejects_nested_symlinks() {
    let place = place();
    let folder = place.workspace.join("real_sub");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("ok.txt"), "ok").unwrap();
    let outside = place.root.join("outside.txt");
    fs::write(&outside, "outside-content").unwrap();
    link(&outside, &folder.join("link.txt"));
    refuses(&place, "real_sub/link.txt");
}

#[cfg(unix)]
#[test]
fn test_path_tree_signature_rejects_symlinks() {
    // The look at the files that decides about a new sandbox is the same one that refuses links. A link that comes later is refused too.
    let place = place();
    let file = place.workspace.join("real.txt");
    fs::write(&file, "real-content").unwrap();
    let input = Input::scan(Some(&place.workspace), &[], MOST).unwrap();
    let outside = place.root.join("outside.txt");
    fs::write(&outside, "real-content").unwrap();
    fs::remove_file(&file).unwrap();
    link(&outside, &file);
    refuses(&place, "real.txt");
    input.copy_to(&place.input).unwrap_err();
    assert!(!place.input.join("real.txt").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn test_path_tree_signature_walks_through_symlinked_root() {
    let place = place();
    let file = place.workspace.join("data.txt");
    fs::write(&file, "v1").unwrap();
    let linked = place.root.join("linked_workspace");
    link(&place.workspace, &linked);
    let fake = usual();
    let options = HyperlightOptions {
        workspace_root: Some(linked),
        ..HyperlightOptions::default()
    };
    let sandboxes = fake.sandboxes();
    let tool = provider(&sandboxes, options).tool();
    let copied = |sandbox: usize| {
        let input = fake.setups()[sandbox].input.clone().unwrap();
        fs::read_to_string(input.join("data.txt")).unwrap()
    };
    execute(&tool, "ok").await;
    execute(&tool, "ok").await;
    assert_eq!(fake.setups().len(), 1);
    assert_eq!(copied(0), "v1");
    // The files changed, so the code needs a sandbox with the new ones.
    fs::write(&file, "v2-content-larger").unwrap();
    execute(&tool, "ok").await;
    assert_eq!(fake.setups().len(), 2);
    assert_eq!(copied(1), "v2-content-larger");
}
