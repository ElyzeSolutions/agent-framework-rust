//! Somebody changes the files between the look and the reading.

use std::fs;
use std::path::Path;

use agent_framework_core::types::Content;
use agent_framework_monty::parts::{CaptureLimits, MountStates};
use agent_framework_tools::sandbox::{FoundFile, read_found};

use super::capture::{limits, sizes, writable};
use crate::common::{files, texts};

/// Captures the files of a folder. The first file is changed after it was found and before it is opened.
fn changed(root: &Path, limits: &CaptureLimits, change: impl FnOnce()) -> Vec<Content> {
    let mut change = Some(change);
    let read = |root: &Path, file: &FoundFile, most: u64| {
        if let Some(change) = change.take() {
            change();
        }
        read_found(root, file, most)
    };
    MountStates::default().written_with(&[writable(root, "/input")], limits, read)
}

#[cfg(unix)]
mod links {
    use std::os::unix::fs::symlink;

    use agent_framework_tools::sandbox::{FileRead, walk};

    use super::*;

    #[test]
    fn test_safe_capture_file_stat_rejects_links_outside_paths_and_non_files() {
        let folder = tempfile::tempdir().unwrap();
        let (root, outside) = (folder.path().join("root"), folder.path().join("outside"));
        fs::create_dir(&root).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(root.join("file.txt"), "payload").unwrap();
        fs::write(outside.join("secret.txt"), "HOST_SECRET").unwrap();
        symlink(&outside, root.join("linked")).unwrap();
        let linked_root = folder.path().join("linked-root");
        symlink(&root, &linked_root).unwrap();

        let limits = CaptureLimits::default().walk;
        let found = walk(&root, limits).files;
        assert_eq!(found.len(), 1);
        let bytes = FileRead::Bytes(b"payload".to_vec());
        assert_eq!(read_found(&root, &found[0], 100), bytes);
        // The same name below another folder is another file.
        assert_eq!(read_found(&outside, &found[0], 100), FileRead::Gone);
        assert_eq!(read_found(&linked_root, &found[0], 100), FileRead::Gone);
        assert!(walk(&linked_root, limits).files.is_empty());
        assert!(walk(&root.join("file.txt"), limits).files.is_empty());
    }

    #[test]
    fn test_capture_written_files_does_not_follow_leaf_link_swapped_in_after_validation() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("writable");
        fs::create_dir(&root).unwrap();
        let artifact = root.join("artifact.txt");
        fs::write(&artifact, "payload").unwrap();
        let secret = folder.path().join("secret.txt");
        fs::write(&secret, "HOST_SECRET").unwrap();
        let contents = changed(&root, &CaptureLimits::default(), || {
            fs::remove_file(&artifact).unwrap();
            symlink(&secret, &artifact).unwrap();
        });
        assert_eq!(files(&contents), []);
    }

    #[test]
    fn test_capture_written_files_does_not_follow_parent_link_swapped_in_after_validation() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("writable");
        let (parent, outside) = (root.join("sub"), folder.path().join("outside"));
        fs::create_dir_all(&parent).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(parent.join("report.txt"), "payload").unwrap();
        fs::write(outside.join("report.txt"), "HOST_SECRET").unwrap();
        let contents = changed(&root, &CaptureLimits::default(), || {
            fs::rename(&parent, root.join("original-sub")).unwrap();
            symlink(&outside, &parent).unwrap();
        });
        assert_eq!(files(&contents), []);
    }

    #[test]
    fn test_capture_written_files_skips_junction_to_outside_directory() {
        for is_before in [true, false] {
            let folder = tempfile::tempdir().unwrap();
            let (root, outside) = (folder.path().join("root"), folder.path().join("outside"));
            fs::create_dir(&root).unwrap();
            fs::create_dir(&outside).unwrap();
            fs::write(outside.join("existing.txt"), "before").unwrap();
            let mounts = [writable(&root, "/input")];
            let limits = CaptureLimits::default();
            if is_before {
                symlink(&outside, root.join("linked")).unwrap();
            }
            let before = MountStates::take(&mounts, &limits);
            if !is_before {
                symlink(&outside, root.join("linked")).unwrap();
            }
            assert_eq!(before.files("/input").unwrap(), [""; 0]);
            fs::write(outside.join("existing.txt"), "modified").unwrap();
            fs::write(outside.join("created.txt"), "created").unwrap();
            fs::write(root.join("report.txt"), "legitimate").unwrap();
            let contents = before.written(&mounts, &limits);
            let expected = [("/input/report.txt", b"legitimate".to_vec())];
            assert_eq!(files(&contents), expected);
            assert_eq!(contents.len(), 1);
        }
    }
}

#[cfg(unix)]
#[test]
fn test_capture_written_files_skips_file_replaced_after_validation() {
    for is_folder in [false, true] {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("writable");
        fs::create_dir(&root).unwrap();
        let artifact = root.join("artifact.txt");
        fs::write(&artifact, "payload").unwrap();
        // It exists before the old file goes away, so the two cannot have the same number.
        let other = folder.path().join("replacement.txt");
        fs::write(&other, "REPLACED").unwrap();
        let contents = changed(&root, &CaptureLimits::default(), || {
            if is_folder {
                fs::remove_file(&artifact).unwrap();
                fs::create_dir(&artifact).unwrap();
            } else {
                fs::rename(&other, &artifact).unwrap();
            }
        });
        assert_eq!(contents, []);
    }
}

#[test]
fn test_capture_written_files_skips_file_removed_after_validation() {
    let folder = tempfile::tempdir().unwrap();
    let artifact = folder.path().join("artifact.txt");
    fs::write(&artifact, "payload").unwrap();
    let contents = changed(folder.path(), &CaptureLimits::default(), || {
        fs::remove_file(&artifact).unwrap();
    });
    assert_eq!(contents, []);
}

#[test]
fn test_capture_written_files_rejects_growth_before_opening() {
    for limits in [limits(1, 5, 8), limits(1, 8, 5)] {
        let folder = tempfile::tempdir().unwrap();
        let growing = folder.path().join("a-growing.bin");
        fs::write(&growing, "xxxx").unwrap();
        fs::write(folder.path().join("z-safe.bin"), "ok").unwrap();
        let contents = changed(folder.path(), &limits, || {
            fs::write(&growing, "xxxxxx").unwrap();
        });
        assert_eq!(files(&contents), [("/input/z-safe.bin", b"ok".to_vec())]);
        assert_eq!(texts(&contents).len(), 1);
    }
}

#[test]
fn test_capture_written_files_bounds_reads_and_charges_actual_bytes() {
    type Case = (usize, usize, usize, u64, &'static [usize], bool);
    let cases: [Case; 5] = [
        (4, 0, 8, 8, &[0, 8], false),
        (4, 5, 4, 8, &[5], true),
        (4, 8, 1, 8, &[8], true),
        (4, 9, 4, 8, &[4], true),
        (0, 1, 0, 0, &[0], true),
    ];
    for (before, after, safe, most, expected, is_omitted) in cases {
        let folder = tempfile::tempdir().unwrap();
        let growing = folder.path().join("a-growing.bin");
        fs::write(&growing, "x".repeat(before)).unwrap();
        fs::write(folder.path().join("z-safe.bin"), "s".repeat(safe)).unwrap();
        let contents = changed(folder.path(), &limits(20, 8, most), || {
            fs::write(&growing, "g".repeat(after)).unwrap();
        });
        assert_eq!(sizes(&contents), expected);
        assert_eq!(texts(&contents).len(), usize::from(is_omitted));
    }
}
