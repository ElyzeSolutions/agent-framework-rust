//! Reading and clearing the files of the code.

use std::fs;
use std::path::{Path, PathBuf};

use agent_framework_core::types::Content;
use agent_framework_hyperlight::SandboxLimits;
use agent_framework_hyperlight::parts::{Folders, collect};
use agent_framework_tools::sandbox::{FileRead, FoundFile, WalkLimits, read_found, walk};
use tempfile::TempDir;

use crate::helpers::{deep, files, wide};

const LOOK: WalkLimits = WalkLimits {
    entries: 100,
    depth: 32,
};

/// An empty output, next to a file that the code must never see.
fn place() -> (TempDir, PathBuf, PathBuf) {
    let base = tempfile::tempdir().unwrap();
    let (output, outside) = (base.path().join("output"), base.path().join("outside"));
    fs::create_dir(&output).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("report.txt"), "HOST_SECRET").unwrap();
    (base, output, outside)
}

fn read(output: &Path) -> Result<Vec<Content>, String> {
    collect(output, &SandboxLimits::default())
}

#[cfg(unix)]
fn link(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(unix)]
#[test]
fn test_collect_output_relative_paths_skips_symlinked_file() {
    let (_base, output, outside) = place();
    fs::write(output.join("report.txt"), "real-report").unwrap();
    link(&outside.join("report.txt"), &output.join("leak.txt"));
    let found = walk(&output, LOOK);
    let names: Vec<_> = found.files.iter().map(FoundFile::name).collect();
    assert_eq!(names, ["report.txt"]);
}

#[cfg(unix)]
#[test]
fn test_collect_output_relative_paths_skips_symlinked_directory() {
    let (_base, output, outside) = place();
    link(&outside, &output.join("linked_dir"));
    let found = walk(&output, LOOK);
    assert!(found.files.is_empty() && found.folders.is_empty());
}

#[test]
fn test_collect_output_relative_paths_bounds_directory_only_breadth() {
    let (_base, output, _) = place();
    wide(&output);
    let limits = SandboxLimits {
        max_output_files: 1,
        ..SandboxLimits::default()
    };
    let error = collect(&output, &limits).unwrap_err();
    assert!(error.contains("traversal entry limit of 100"), "{error}");
}

#[test]
fn test_collect_output_relative_paths_bounds_nesting_depth() {
    let (_base, output, _) = place();
    deep(&output, 32);
    assert_eq!(read(&output).unwrap(), []);
    fs::remove_dir_all(output.join("level-0")).unwrap();
    deep(&output, 33);
    let error = read(&output).unwrap_err();
    assert!(error.contains("nesting depth limit of 32"), "{error}");
}

#[test]
fn test_collect_output_relative_paths_surfaces_scandir_failure() {
    let (_base, output, _) = place();
    fs::remove_dir(&output).unwrap();
    let error = read(&output).unwrap_err();
    assert_eq!(error, "Could not enumerate output directory safely.");
}

#[test]
fn test_parse_output_files_collects_legitimate_nested_file() {
    let (_base, output, _) = place();
    fs::create_dir(output.join("nested")).unwrap();
    fs::write(output.join("nested/report.txt"), "nested-report").unwrap();
    let contents = read(&output).unwrap();
    let expected = ("/output/nested/report.txt", b"nested-report".to_vec());
    assert_eq!(files(&contents), [expected]);
}

#[cfg(unix)]
#[test]
fn test_parse_output_files_skips_symlink_to_host_file() {
    let (_base, output, outside) = place();
    fs::write(output.join("report.txt"), "real-report").unwrap();
    link(&outside.join("report.txt"), &output.join("leak.txt"));
    let contents = read(&output).unwrap();
    let expected = ("/output/report.txt", b"real-report".to_vec());
    assert_eq!(files(&contents), [expected]);
}

#[cfg(unix)]
#[test]
fn test_parse_output_files_rejects_intermediate_dir_symlink() {
    let (_base, output, outside) = place();
    link(&outside, &output.join("sub"));
    assert_eq!(read(&output).unwrap(), []);
}

#[cfg(unix)]
#[test]
fn test_parse_output_files_rejects_intermediate_dir_swap_after_validation() {
    let (_base, output, outside) = place();
    let folder = output.join("sub");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("report.txt"), "safe-report").unwrap();
    let found = walk(&output, LOOK);
    fs::rename(&folder, output.join("original-sub")).unwrap();
    link(&outside, &folder);
    let bytes = read_found(&output, &found.files[0], 1000);
    assert_eq!(bytes, FileRead::Gone);
}

#[test]
fn test_clear_directory_bounds_directory_only_breadth() {
    let mut folders = Folders::new().unwrap();
    wide(&folders.output());
    let error = folders.clear_output(100).unwrap_err();
    assert!(error.to_string().contains("more than 100"));
    assert_eq!(fs::read_dir(folders.output()).unwrap().count(), 1);
}

#[test]
fn test_clear_directory_bounds_nesting_depth() {
    // Here the depth has no limit. A folder only moves away, and later no path becomes long.
    let mut folders = Folders::new().unwrap();
    deep(&folders.output(), 3);
    // One path of this depth would be too long for the system.
    let mut top = folders.output().join("level-0");
    for index in 0..40 {
        let above = folders
            .output()
            .join(format!("{index}-{}", "x".repeat(200)));
        fs::create_dir(&above).unwrap();
        fs::rename(&top, above.join("level-0")).unwrap();
        top = above;
    }
    folders.clear_output(100).unwrap();
    assert_eq!(fs::read_dir(folders.output()).unwrap().count(), 0);
    folders.empty_trash().unwrap();
    let base = folders.output().parent().unwrap().to_owned();
    assert_eq!(fs::read_dir(base.join("trash")).unwrap().count(), 0);
    drop(folders);
    assert!(!base.exists());
}

#[test]
fn test_is_safe_output_file_rejects_parent_traversal() {
    let (_base, output, _) = place();
    let name = "../outside/report.txt";
    let secret = FoundFile::at(&output, name).unwrap();
    assert_eq!(read_found(&output, &secret, 1000), FileRead::Gone);
}

#[cfg(unix)]
#[test]
fn test_is_safe_output_file_rejects_runtime_resolve_failures() {
    let (_base, output, _) = place();
    let file = output.join("report.txt");
    fs::write(&file, "artifact").unwrap();
    let found = walk(&output, LOOK);
    // A link to itself has no end.
    fs::remove_file(&file).unwrap();
    link(&file, &file);
    assert_eq!(read_found(&output, &found.files[0], 1000), FileRead::Gone);
    assert_eq!(read(&output).unwrap(), []);
}

#[test]
fn test_parse_output_files_collects_real_output_file() {
    let (_base, output, _) = place();
    fs::write(output.join("report.txt"), "artifact").unwrap();
    let contents = read(&output).unwrap();
    let expected = ("/output/report.txt", b"artifact".to_vec());
    assert_eq!(files(&contents), [expected]);
}

#[test]
fn test_execute_code_tool_bounds_file_growth_after_fstat() {
    let (_base, output, _) = place();
    let file = output.join("growing.bin");
    fs::write(&file, "data").unwrap();
    let found = walk(&output, LOOK);
    fs::write(&file, "dataX").unwrap();
    let bytes = read_found(&output, &found.files[0], found.files[0].size());
    assert_eq!(bytes, FileRead::TooLarge);
}

#[test]
fn test_execute_code_tool_streams_directory_enumeration_to_count_limit() {
    // The look at the folder ends at its limit. It does not first make a list of everything.
    let (_base, output, _) = place();
    for index in 0..50 {
        fs::write(output.join(format!("report-{index}.txt")), "x").unwrap();
    }
    let found = walk(
        &output,
        WalkLimits {
            entries: 3,
            depth: 1,
        },
    );
    assert_eq!(found.files.len(), 3);
    assert!(found.problem.is_some());
}
