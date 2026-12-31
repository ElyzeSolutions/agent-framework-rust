use std::fs;
use std::path::{Path, PathBuf};

use agent_framework_tools::code_act::parts::check_python;
use agent_framework_tools::code_act::{
    CodeActError, CodeActOptions, CodeActProvider, ValidationOptions, code_function,
};

use crate::host::FakeHost;

/// The scripts are not there: nothing may start here.
fn options(is_checked: bool) -> CodeActOptions {
    let validation = ValidationOptions {
        script: Some("unused-validator.py".into()),
        ..ValidationOptions::default()
    };
    CodeActOptions {
        runner_script: Some("unused-runner.py".into()),
        validation: is_checked.then_some(validation),
        ..CodeActOptions::default()
    }
}

/// The errors of the provider and of the function, with the check and without it.
fn errors(python: &Path) -> Vec<CodeActError> {
    let both = [true, false].map(|is_checked| {
        [
            CodeActProvider::new(python, options(is_checked)).unwrap_err(),
            code_function(python, options(is_checked)).unwrap_err(),
        ]
    });
    both.into_iter().flatten().collect()
}

fn is_missing(error: &CodeActError, python: &Path) -> bool {
    matches!(error, CodeActError::MissingPython(path) if path == python)
}

#[test]
fn constructors_reject_non_fully_qualified_paths() {
    for python in [
        "python.exe",
        "python3",
        "./python3",
        "../python3",
        r".\python.exe",
        r"..\python.exe",
        "C:python.exe",
        r"\python.exe",
    ] {
        for error in errors(Path::new(python)) {
            assert!(matches!(error, CodeActError::Options(_)), "{error}");
        }
        let windows = FakeHost::windows("", &[python]);
        let error = check_python(Path::new(python), &windows).unwrap_err();
        assert!(matches!(error, CodeActError::Options(_)), "{error}");
    }
}

#[test]
fn constructors_reject_root_relative_paths_on_windows() {
    let python = "/usr/bin/python3";
    let windows = FakeHost::windows("", &[python]);
    let error = check_python(Path::new(python), &windows).unwrap_err();
    assert!(matches!(error, CodeActError::Options(_)), "{error}");
    check_python(Path::new(python), &FakeHost::posix(&[python])).unwrap();
}

#[test]
fn constructors_reject_paths_without_extension_on_windows() {
    let files = [r"C:\Python312\python", r"C:\Python312\python.exe"];
    let windows = FakeHost::windows("", &files);
    let error = check_python(Path::new(files[0]), &windows).unwrap_err();
    assert!(matches!(error, CodeActError::Options(_)), "{error}");
    check_python(Path::new(files[1]), &windows).unwrap();
}

#[test]
fn constructors_reject_missing_absolute_paths() {
    let folder = tempfile::tempdir().unwrap();
    let python = folder.path().join("missing.exe");
    for error in errors(&python) {
        assert!(is_missing(&error, &python), "{error}");
    }
}

#[test]
fn constructors_reject_directory_paths() {
    let folder = tempfile::tempdir().unwrap();
    let python: PathBuf = folder.path().join("python.exe");
    fs::create_dir(&python).unwrap();
    for error in errors(&python) {
        assert!(is_missing(&error, &python), "{error}");
    }
}

#[test]
fn constructors_accept_existing_absolute_paths_with_spaces() {
    let folder = tempfile::tempdir().unwrap();
    let python = folder.path().join("python interpreter.exe");
    // Nobody runs this file.
    fs::write(&python, "").unwrap();
    for is_checked in [true, false] {
        CodeActProvider::new(&python, options(is_checked)).unwrap();
        let function = code_function(&python, options(is_checked)).unwrap();
        assert_eq!(function.name(), "execute_code");
    }
}
