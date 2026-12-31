use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_hosting::{HostError, Owner, new_id};
use agent_framework_testkit::Logs;

#[test]
fn a_failed_run_tells_the_caller_nothing_and_the_log_everything() {
    let logs = Logs::start();
    let error = Error::new(ErrorKind::Agent, "https://secret.example/key=abc");

    let told = HostError::from_run(&error);

    assert_eq!(told.status, 500);
    assert!(!told.to_json().to_string().contains("secret"));
    let lines = logs.lines();
    assert!(lines.iter().any(|(_, line)| line.contains("key=abc")));
}

#[test]
fn an_owner_does_not_show_itself() {
    let owner = Owner::new("ana@example.org").unwrap();
    assert_eq!(format!("{owner:?}"), "Owner");
    assert!(Owner::new(" \n").is_err());
}

#[test]
fn a_new_id_has_a_prefix_and_is_new() {
    let id = new_id("resp");
    assert_eq!(id.len(), 37);
    assert!(id.starts_with("resp_"));
    assert_ne!(id, new_id("resp"));
}
