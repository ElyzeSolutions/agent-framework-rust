//! What the code gets from this computer, and what comes back.

use std::path::Path;

use agent_framework_tools::code_act::parts::{MountSnapshot, code_variables};
use agent_framework_tools::code_act::{CodeActLimits, CodeActOptions, FileMount};
use tempfile::tempdir;

use crate::host::{FakeHost, strings};

fn mount(path: &Path) -> [FileMount; 1] {
    [FileMount::new(path, "/output").unwrap()]
}

fn paths(mounts: &[FileMount], before: &MountSnapshot) -> Vec<String> {
    let written = before.written(mounts, &CodeActLimits::default());
    let paths = written.iter().map(|content| {
        let path = content.additional_properties.get("path");
        path.and_then(|path| path.as_str())
            .or_else(|| content.as_text())
            .unwrap()
            .to_owned()
    });
    paths.collect()
}

/// A link can lead to any file, and nobody writes into a pipe: to read it would wait for ever.
#[cfg(unix)]
#[test]
fn links_and_pipes_are_left_out() {
    let folder = tempdir().unwrap();
    let other = tempdir().unwrap();
    std::fs::write(other.path().join("secret"), "secret").unwrap();
    let mounts = mount(folder.path());
    let before = MountSnapshot::take(&mounts);
    let link = |from: &str, to: &Path| std::os::unix::fs::symlink(to, folder.path().join(from));
    link("folder", other.path()).unwrap();
    link("file", &other.path().join("secret")).unwrap();
    link("loop", folder.path()).unwrap();
    let pipe = std::process::Command::new("mkfifo")
        .arg(folder.path().join("pipe"))
        .status();
    assert!(pipe.unwrap().success());
    std::fs::write(folder.path().join("real"), "x").unwrap();
    assert_eq!(paths(&mounts, &before), strings(&["/output/real"]));
}

#[test]
fn a_mount_can_be_one_file() {
    let folder = tempdir().unwrap();
    let file = folder.path().join("data.csv");
    std::fs::write(&file, "a").unwrap();
    let mounts = mount(&file);
    let before = MountSnapshot::take(&mounts);
    assert_eq!(paths(&mounts, &before), strings(&[]));
    std::fs::write(&file, "a,b").unwrap();
    let written = before.written(&mounts, &CodeActLimits::default());
    assert_eq!(paths(&mounts, &before), strings(&["/output"]));
    assert_eq!(written[0].to_json()["media_type"], "text/csv");
}

#[test]
fn a_million_files_do_not_fill_the_answer() {
    let folder = tempdir().unwrap();
    let mounts = mount(folder.path());
    let before = MountSnapshot::take(&mounts);
    for number in 0..1003 {
        std::fs::write(folder.path().join(format!("{number:04}")), "").unwrap();
    }
    let paths = paths(&mounts, &before);
    assert_eq!(paths.len(), 1001);
    assert_eq!(paths[999], "/output/0999");
    assert_eq!(paths[1000], "[3 more files omitted: too many files]");
}

/// Python on Windows does not find its library without them. Nothing else comes from this process.
#[test]
fn python_on_windows_gets_a_few_variables() {
    let host = FakeHost::windows(r"C:\bin", &[])
        .with("SystemRoot", r"C:\Windows")
        .with("TEMP", r"C:\Temp")
        .with("TMP", "")
        .with("SECRET", "secret");
    let own = [("temp".into(), r"D:\Temp".into())].into();
    let variables = code_variables(&own, &host);
    let expected = [
        ("SystemRoot".into(), r"C:\Windows".into()),
        ("temp".into(), r"D:\Temp".into()),
    ];
    assert_eq!(variables, expected.into());
    assert_eq!(code_variables(&own, &FakeHost::posix(&[])), own);
}

#[test]
fn a_log_of_the_options_has_no_value_of_a_variable() {
    let options = CodeActOptions {
        environment: [("API_KEY".into(), "top secret".into())].into(),
        ..CodeActOptions::default()
    };
    let log = format!("{options:?}");
    assert!(log.contains("API_KEY") && !log.contains("top secret"));
}
