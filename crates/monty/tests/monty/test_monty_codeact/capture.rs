//! Which written files become part of the result.

use std::fs;
use std::path::{Path, PathBuf};

use agent_framework_core::types::Content;
use agent_framework_monty::parts::{CaptureLimits, MountStates};
use agent_framework_monty::{FileMount, MountMode};
use agent_framework_tools::sandbox::{FileRead, FoundFile, read_found};
use tempfile::TempDir;

use crate::common::{files, texts};

pub fn writable(root: &Path, path: &str) -> FileMount {
    let mount = FileMount::new(root, path).unwrap();
    mount.with_mode(MountMode::ReadWrite)
}

pub fn limits(count: usize, file_bytes: u64, all_bytes: u64) -> CaptureLimits {
    CaptureLimits {
        files: count,
        file_bytes,
        all_bytes,
        ..CaptureLimits::default()
    }
}

/// The captured files, and how often a file was read with which limit.
pub fn capture(mounts: &[FileMount], limits: &CaptureLimits) -> (Vec<Content>, Vec<u64>) {
    let mut reads = Vec::new();
    let read = |root: &Path, file: &FoundFile, most: u64| {
        reads.push(most);
        read_found(root, file, most)
    };
    let contents = MountStates::default().written_with(mounts, limits, read);
    (contents, reads)
}

pub fn sizes(contents: &[Content]) -> Vec<usize> {
    let files = files(contents);
    files.iter().map(|(_, bytes)| bytes.len()).collect()
}

fn folder(parent: &TempDir, name: &str) -> PathBuf {
    let path = parent.path().join(name);
    fs::create_dir(&path).unwrap();
    path
}

#[test]
fn test_capture_written_files_returns_new_files_and_omits_large_ones() {
    let root = tempfile::tempdir().unwrap();
    let work = folder(&root, "writable");
    let readonly = folder(&root, "readonly");
    fs::create_dir(work.join("nested")).unwrap();
    fs::write(work.join("existing.txt"), "before").unwrap();
    fs::write(work.join("unchanged.txt"), "same").unwrap();
    fs::write(work.join("nested/report.txt"), "old").unwrap();
    fs::write(readonly.join("ignored.txt"), "unchanged").unwrap();
    let read_only = FileMount::new(&readonly, "/readonly").unwrap();
    let mounts = [
        writable(&work, "/work"),
        read_only.with_mode(MountMode::ReadOnly),
    ];
    let limits = limits(20, 8, 100);
    let before = MountStates::take(&mounts, &limits);
    let known = before.files("/work").unwrap();
    assert_eq!(
        known,
        ["existing.txt", "nested/report.txt", "unchanged.txt"]
    );
    assert_eq!(before.files("/readonly"), None);

    fs::write(work.join("existing.txt"), "after").unwrap();
    fs::write(work.join("nested/report.txt"), "updated").unwrap();
    fs::write(work.join("artifact.bin"), [0, 1]).unwrap();
    fs::write(work.join("large.txt"), "123456789").unwrap();
    let written = before.written(&mounts, &limits);
    let expected = [
        ("/work/artifact.bin", vec![0, 1]),
        ("/work/existing.txt", b"after".to_vec()),
        ("/work/nested/report.txt", b"updated".to_vec()),
    ];
    assert_eq!(files(&written), expected);
    let notes = texts(&written);
    assert!(notes.len() == 1 && notes[0].contains("omitted"));
}

#[test]
fn test_capture_written_files_default_limits() {
    let limits = CaptureLimits::default();
    assert_eq!(limits.files, 20);
    assert_eq!(limits.file_bytes, 5 * 1024 * 1024);
    assert_eq!(limits.all_bytes, 20 * 1024 * 1024);
}

#[test]
fn test_capture_written_files_bounds_empty_attachment_count() {
    for file_count in [0, 19, 20, 21] {
        for mount_count in [1, 2] {
            let root = tempfile::tempdir().unwrap();
            let mounts: Vec<_> = (0..mount_count)
                .map(|index| writable(&folder(&root, &index.to_string()), &format!("/work{index}")))
                .collect();
            for index in 0..file_count {
                let folder = mounts[index % mount_count].host_path();
                fs::write(folder.join(format!("{index:02}.bin")), "").unwrap();
            }
            let (contents, reads) = capture(&mounts, &limits(20, 8, 100));
            let expected = file_count.min(20);
            assert_eq!(sizes(&contents), vec![0; expected]);
            assert_eq!(texts(&contents).len(), usize::from(file_count > 20));
            assert_eq!(reads.len(), expected);
        }
    }
}

#[test]
fn test_capture_written_files_bounds_total_bytes_across_mounts() {
    let cases: [(&[usize], &[usize], bool); 5] = [
        (&[4, 3], &[4, 3], false),
        (&[4, 4], &[4, 4], false),
        (&[4, 5, 4], &[4, 4], true),
        (&[8, 1, 0], &[8, 0], true),
        (&[3, 0, 6, 5], &[3, 0, 5], true),
    ];
    for (written, expected, is_omitted) in cases {
        let root = tempfile::tempdir().unwrap();
        let folders = [folder(&root, "first"), folder(&root, "second")];
        let mounts = [
            writable(&folders[0], "/work0"),
            writable(&folders[1], "/work1"),
        ];
        for (index, size) in written.iter().enumerate() {
            let path = folders[index.min(1)].join(format!("{index:02}.bin"));
            fs::write(path, "x".repeat(*size)).unwrap();
        }
        let (contents, reads) = capture(&mounts, &limits(20, 8, 8));
        assert_eq!(sizes(&contents), expected);
        assert_eq!(texts(&contents).len(), usize::from(is_omitted));
        let mut left = 8;
        assert_eq!(reads.len(), expected.len());
        for (most, size) in reads.iter().zip(expected) {
            assert_eq!(*most, left);
            left -= *size as u64;
        }
    }
}

#[test]
fn test_capture_written_files_does_not_charge_skipped_files() {
    for is_unchanged in [true, false] {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("a-ignored.bin"), "xx").unwrap();
        let mounts = [writable(root.path(), "/work")];
        let limits = limits(1, 8, 2);
        let before = if is_unchanged {
            MountStates::take(&mounts, &limits)
        } else {
            MountStates::default()
        };
        fs::write(root.path().join("z-safe.bin"), "ok").unwrap();
        let read = |root: &Path, file: &FoundFile, most: u64| {
            if file.name() == "a-ignored.bin" {
                return FileRead::Gone;
            }
            read_found(root, file, most)
        };
        let contents = before.written_with(&mounts, &limits, read);
        assert_eq!(files(&contents), [("/work/z-safe.bin", b"ok".to_vec())]);
        assert_eq!(contents.len(), 1);
    }
}

#[test]
fn test_capture_written_files_bounds_omission_output() {
    let root = tempfile::tempdir().unwrap();
    for index in 0..32 {
        let name = format!("{index:02}-{}.bin", "x".repeat(100));
        fs::write(root.path().join(name), "xxx").unwrap();
    }
    let (contents, reads) = capture(&[writable(root.path(), "/work")], &limits(20, 2, 100));
    let notes = texts(&contents);
    assert_eq!((contents.len(), notes.len()), (1, 1));
    assert!(notes[0].contains("omitted") && notes[0].len() < 200);
    assert_eq!(reads, [0_u64; 0]);
}

#[test]
fn test_capture_written_files_resets_budgets_between_calls() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("first.bin"), "ok").unwrap();
    fs::write(root.path().join("second.bin"), "no").unwrap();
    for _ in 0..2 {
        let (contents, _) = capture(&[writable(root.path(), "/work")], &limits(1, 8, 2));
        assert_eq!(files(&contents), [("/work/first.bin", b"ok".to_vec())]);
        assert_eq!(texts(&contents).len(), 1);
    }
}

#[cfg(unix)]
#[test]
fn test_iter_real_files_fails_closed_when_reparse_probe_raises() {
    use std::os::unix::fs::PermissionsExt;

    use agent_framework_tools::sandbox::walk;

    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("readable.txt"), "safe").unwrap();
    let blocked = folder(&root, "blocked");
    fs::write(blocked.join("secret.txt"), "secret").unwrap();
    let limits = CaptureLimits::default().walk;
    let before = walk(root.path(), limits).files;
    let secret = before
        .iter()
        .find(|file| file.name() == "blocked/secret.txt");
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o000)).unwrap();
    // A test as root can read everything.
    if blocked.read_dir().is_err() {
        let found = walk(root.path(), limits);
        let names: Vec<_> = found.files.iter().map(FoundFile::name).collect();
        assert_eq!(names, ["readable.txt"]);
        assert!(found.problem.is_some());
        assert_eq!(
            read_found(root.path(), secret.unwrap(), 100),
            FileRead::Gone
        );
    }
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o700)).unwrap();
}
