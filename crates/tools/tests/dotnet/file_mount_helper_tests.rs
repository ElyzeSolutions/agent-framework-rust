use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use agent_framework_core::types::{Content, DataUri};
use agent_framework_tools::code_act::parts::MountSnapshot;
use agent_framework_tools::code_act::{CodeActError, CodeActLimits, FileMount, MountMode};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use tempfile::tempdir;

fn mount(folder: &Path, path: &str) -> FileMount {
    FileMount::new(folder, path).unwrap().normalized().unwrap()
}

/// The path, the media type and the bytes of a file, or the text about it.
fn parts(content: &Content) -> Result<(String, String, Vec<u8>), String> {
    if let Some(text) = content.as_text() {
        return Err(text.to_owned());
    }
    let json = content.to_json();
    let uri = DataUri::parse(json["uri"].as_str().unwrap()).unwrap();
    let path = content.additional_properties["path"].as_str().unwrap();
    let media_type = json["media_type"].as_str().unwrap().to_owned();
    Ok((
        path.to_owned(),
        media_type,
        STANDARD.decode(uri.payload).unwrap(),
    ))
}

fn written(mounts: &[FileMount], before: &MountSnapshot, limits: CodeActLimits) -> Vec<Content> {
    before.written(mounts, &limits)
}

#[test]
fn normalize_retains_file_mount_settings() {
    let folder = tempdir().unwrap();
    let file = folder.path().join("notes.txt");
    fs::write(&file, "Notes").unwrap();
    let mount = FileMount::new(&file, r" \input\.\notes.txt ").unwrap();
    let mount = mount.with_mode(MountMode::ReadOnly).with_write_limit(0);
    let mount = mount.normalized().unwrap();
    assert_eq!(mount.host_path(), file);
    assert_eq!(mount.mount_path(), "/input/notes.txt");
    assert_eq!(mount.mode(), MountMode::ReadOnly);
    assert_eq!(mount.write_limit(), Some(0));
}

/// A limit below 0 has no value in Rust.
#[test]
fn normalize_rejects_missing_host_and_negative_budget() {
    let folder = tempdir().unwrap();
    let missing = folder.path().join("missing");
    let error = FileMount::new(&missing, "/input").unwrap().normalized();
    let error = error.unwrap_err();
    assert!(error.to_string().contains(missing.to_str().unwrap()));
    assert!(matches!(error, CodeActError::MissingMount(path) if path == missing));
}

#[test]
fn capture_written_files_includes_same_length_update() {
    let folder = tempdir().unwrap();
    let mounts = [mount(folder.path(), "/output")];
    let path = folder.path().join("notes.txt");
    fs::write(&path, [1, 2]).unwrap();
    let old = SystemTime::UNIX_EPOCH + Duration::from_hours(438_288);
    let file = fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(old).unwrap();
    let before = MountSnapshot::take(&mounts);
    let unchanged = written(&mounts, &before, CodeActLimits::default());
    assert_eq!(unchanged.len(), 0);

    fs::write(&path, [3, 4]).unwrap();
    let written = written(&mounts, &before, CodeActLimits::default());
    let [file] = written.as_slice() else {
        panic!("{written:?}");
    };
    let (path, _, bytes) = parts(file).unwrap();
    assert_eq!((path.as_str(), bytes), ("/output/notes.txt", vec![3, 4]));
}

#[test]
fn capture_written_files_labels_nested_artifacts() {
    for (name, media_type) in [
        ("notes.txt", "text/plain"),
        ("result.JSON", "application/json"),
        ("report.xml", "application/xml"),
        ("page.html", "text/html"),
        ("style.css", "text/css"),
        ("index.js", "application/javascript"),
        ("diagram.PNG", "image/png"),
        ("photo.jpg", "image/jpeg"),
        ("photo.jpeg", "image/jpeg"),
        ("animation.gif", "image/gif"),
        ("icon.svg", "image/svg+xml"),
        ("document.pdf", "application/pdf"),
        ("bundle.zip", "application/zip"),
        ("summary.csv", "text/csv"),
        ("readme.md", "text/markdown"),
        ("example.py", "text/x-python"),
        ("Example.cs", "text/x-csharp"),
        ("artifact", "application/octet-stream"),
    ] {
        let folder = tempdir().unwrap();
        let mounts = [mount(folder.path(), "/output")];
        let nested = folder.path().join("nested");
        fs::create_dir(&nested).unwrap();
        fs::write(nested.join("unchanged.txt"), "Old").unwrap();
        let before = MountSnapshot::take(&mounts);
        fs::write(nested.join(name), [1, 2, 3]).unwrap();

        let written = written(&mounts, &before, CodeActLimits::default());
        let [file] = written.as_slice() else {
            panic!("{written:?}");
        };
        let expected = (
            format!("/output/nested/{name}"),
            media_type.to_owned(),
            vec![1, 2, 3],
        );
        assert_eq!(parts(file).unwrap(), expected);
    }
}

#[test]
fn capture_written_files_captures_new_writable_mount_but_not_read_only_mount() {
    let folder = tempdir().unwrap();
    let inside = |name: &str| folder.path().join(name);
    fs::create_dir(inside("static")).unwrap();
    let reading = FileMount::new(inside("static"), "/input").unwrap();
    let mounts = [
        reading.with_mode(MountMode::ReadOnly),
        FileMount::new(inside("created"), "/output").unwrap(),
        FileMount::new(inside("missing"), "/missing").unwrap(),
    ];
    let before = MountSnapshot::take(&mounts);
    fs::create_dir(inside("created")).unwrap();
    fs::write(inside("created").join("result.txt"), "Ready").unwrap();
    fs::write(inside("static").join("input.txt"), "Reference").unwrap();

    let written = written(&mounts, &before, CodeActLimits::default());
    assert_eq!(before.count("/input"), None);
    assert_eq!(before.count("/output"), Some(0));
    let [file] = written.as_slice() else {
        panic!("{written:?}");
    };
    assert_eq!(parts(file).unwrap().0, "/output/result.txt");
}

#[test]
fn capture_written_files_per_file_limit_returns_text_placeholder() {
    let folder = tempdir().unwrap();
    let mounts = [mount(folder.path(), "/output")];
    let before = MountSnapshot::take(&mounts);
    fs::write(folder.path().join("big.bin"), [0; 2048]).unwrap();
    let limits = CodeActLimits {
        file: 1024,
        ..CodeActLimits::default()
    };
    let written = written(&mounts, &before, limits);
    let [file] = written.as_slice() else {
        panic!("{written:?}");
    };
    let expected = "[file /output/big.bin omitted: exceeds per-file capture limit]";
    assert_eq!(parts(file).unwrap_err(), expected);
}

#[test]
fn capture_written_files_per_mount_limit_omits_second_file() {
    let folder = tempdir().unwrap();
    let mounts = [mount(folder.path(), "/output").with_write_limit(600)];
    let before = MountSnapshot::take(&mounts);
    for name in ["b.bin", "a.bin"] {
        fs::write(folder.path().join(name), [0; 400]).unwrap();
    }
    let written = written(&mounts, &before, CodeActLimits::default());
    let [first, second] = written.as_slice() else {
        panic!("{written:?}");
    };
    assert_eq!(parts(first).unwrap().0, "/output/a.bin");
    let expected = "[file /output/b.bin omitted: per-mount capture limit reached]";
    assert_eq!(parts(second).unwrap_err(), expected);
}

#[test]
fn capture_written_files_total_limit_omits_across_mounts() {
    let (one, two) = (tempdir().unwrap(), tempdir().unwrap());
    let mounts = [mount(one.path(), "/a"), mount(two.path(), "/b")];
    let before = MountSnapshot::take(&mounts);
    fs::write(one.path().join("a.bin"), [0; 500]).unwrap();
    fs::write(two.path().join("b.bin"), [0; 500]).unwrap();
    let limits = CodeActLimits {
        all_files: 600,
        ..CodeActLimits::default()
    };
    let written = written(&mounts, &before, limits);
    let [first, second] = written.as_slice() else {
        panic!("{written:?}");
    };
    assert_eq!(parts(first).unwrap().0, "/a/a.bin");
    let expected = "[file /b/b.bin omitted: total capture limit reached]";
    assert_eq!(parts(second).unwrap_err(), expected);
}
