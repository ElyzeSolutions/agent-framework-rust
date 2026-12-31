use agent_framework_harness::files::normal_file;

use crate::stores::refused;

#[test]
fn normalize_relative_path_consecutive_separators_collapsed() {
    for (path, expected) in [
        ("folder//file.md", "folder/file.md"),
        ("a///b////c.txt", "a/b/c.txt"),
    ] {
        assert_eq!(normal_file(path).unwrap(), expected);
    }
}

#[test]
fn normalize_relative_path_drive_root_throws() {
    for path in ["C:\\file.md", "C:/file.md", "D:file.md"] {
        refused(normal_file(path), "Invalid path");
    }
}
