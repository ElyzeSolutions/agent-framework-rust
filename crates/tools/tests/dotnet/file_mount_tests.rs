use std::path::Path;

use agent_framework_tools::code_act::{CodeActError, FileMount, MountMode};

#[test]
fn constructor_assigns_properties() {
    let mount = FileMount::new("/host/data", "/app/data").unwrap();
    let mount = mount.with_mode(MountMode::ReadOnly).with_write_limit(1024);
    assert_eq!(mount.host_path(), Path::new("/host/data"));
    assert_eq!(mount.mount_path(), "/app/data");
    assert_eq!(mount.mode(), MountMode::ReadOnly);
    assert_eq!(mount.write_limit(), Some(1024));
}

#[test]
fn constructor_defaults_are_read_write_with_no_limit() {
    let mount = FileMount::new("/host/data", "/app/data").unwrap();
    assert_eq!(mount.mode(), MountMode::ReadWrite);
    assert_eq!(mount.write_limit(), None);
}

#[test]
fn constructor_requires_paths() {
    for (host, path) in [("", "/app/data"), (" ", "/app/data"), ("/host/data", "")] {
        let error = FileMount::new(host, path).unwrap_err();
        assert!(matches!(error, CodeActError::Options(_)), "{error}");
    }
}
