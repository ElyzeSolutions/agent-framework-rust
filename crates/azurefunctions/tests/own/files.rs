//! The files for the Functions host.

use std::fs;

use agent_framework_azurefunctions::{AppSettings, FunctionApp, host_json};
use agent_framework_core::types::Result;
use serde_json::Value;

use crate::host::{Echo, app, app_with};

fn all() -> AppSettings {
    AppSettings {
        mcp_tools: true,
        ..AppSettings::default()
    }
}

fn read(file: &std::path::Path) -> Value {
    serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap()
}

#[test]
fn each_function_has_a_folder() {
    let folder = tempfile::tempdir().unwrap();
    let app = app_with(all(), [Echo::named("Weather Agent")]);

    app.write_functions(folder.path()).unwrap();

    let mut names: Vec<_> = fs::read_dir(folder.path())
        .unwrap()
        .map(|one| one.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    assert_eq!(names.len(), 4);
    assert!(names[0].eq_ignore_ascii_case("dafx-Weather_Agent"));
    assert_eq!(
        names[1..],
        [
            "health_check",
            "http-Weather_Agent",
            "mcptool-Weather_Agent"
        ]
    );
    let entity = read(&folder.path().join(&names[0]).join("function.json"));
    let binding = &entity["bindings"][0];
    assert_eq!(binding["type"], "entityTrigger");
    let name = binding["entityName"].as_str().unwrap();
    assert!(name.eq_ignore_ascii_case("dafx-Weather Agent"), "{name}");
}

/// With such an output the host would read the answer of a durable function in a wrong way.
#[test]
fn only_http_functions_have_an_output() {
    let app = app_with(all(), [Echo::named("Writer")]);

    for function in app.functions().unwrap() {
        let has_output = function
            .bindings()
            .iter()
            .any(|one| one["direction"] == "out");
        assert_eq!(
            has_output,
            function.trigger() == "httpTrigger",
            "{function:?}"
        );
    }
}

/// A running host starts again when a file changes.
#[test]
fn a_file_that_is_the_same_stays() {
    let folder = tempfile::tempdir().unwrap();
    let app = app([Echo::named("Writer")]);
    app.write_functions(folder.path()).unwrap();
    let file = folder.path().join("health_check").join("function.json");
    let time = || fs::metadata(&file).unwrap().modified().unwrap();
    let before = time();

    app.write_functions(folder.path()).unwrap();

    assert_eq!(time(), before);
}

#[test]
fn a_step_of_the_program_is_a_function() -> Result<()> {
    let mut app = FunctionApp::new(AppSettings::default());
    app.tasks()
        .orchestration("publish", "1", ["send".to_owned()], |_, input| Ok(input))?;
    app.tasks()
        .orchestration("publish", "2", ["send".to_owned()], |_, input| Ok(input))?;

    let functions = app.functions()?;

    // Both versions have one function: the host knows no versions.
    let found: Vec<_> = functions
        .iter()
        .map(|one| (one.name(), one.trigger()))
        .collect();
    assert_eq!(
        found,
        [
            ("health_check", "httpTrigger"),
            ("publish", "orchestrationTrigger")
        ]
    );
    Ok(())
}

/// The host does not see the difference between the two names.
#[test]
fn two_names_for_one_function_are_an_error() {
    let mut app = app([Echo::named("a b")]);

    let error = app.add_agent(Echo::named("a_b")).unwrap_err();

    assert!(error.to_string().contains("http-a_b"), "{error}");
    assert_eq!(app.agents().count(), 1);
    assert!(app.into_handler().is_ok());
}

#[test]
fn a_name_that_breaks_a_route_is_an_error() {
    for name in ["a/b", "a{b}", "a?b", "a#b", "a@b", "a\nb"] {
        assert!(app([]).add_agent(Echo::named(name)).is_err(), "{name:?}");
    }
}

#[test]
fn the_host_sends_each_request_as_json() {
    let host = host_json("my-app");

    let handler = &host["customHandler"];
    assert_eq!(handler["enableForwardingHttpRequest"], false);
    assert_eq!(handler["description"]["defaultExecutablePath"], "my-app");
    let durable = &host["extensions"]["durableTask"];
    assert_eq!(durable["storageProvider"]["workItemFilteringEnabled"], true);
    // With the rule of the host, a run of a workflow with a version waits for ever.
    assert_eq!(durable["versionMatchStrategy"], "None");
}
