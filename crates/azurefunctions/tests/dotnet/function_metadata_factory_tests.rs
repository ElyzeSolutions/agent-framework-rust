use agent_framework_azurefunctions::{AppSettings, FunctionApp, FunctionDefinition, host_json};
use agent_framework_core::BoxFuture;
use agent_framework_durable::AddressVersion;
use agent_framework_durable::worker::{ActivityCall, ActivityHandler, Fault};
use serde_json::{Value, json};

use crate::host::{Echo, app, app_with};

fn only(app: &FunctionApp, trigger: &str) -> FunctionDefinition {
    let functions = app.functions().unwrap();
    let mut found = functions.into_iter().filter(|one| one.trigger() == trigger);
    let function = found.next().unwrap();
    assert!(found.next().is_none());
    function
}

fn check_entity(version: AddressVersion, name: &str) {
    let settings = AppSettings {
        address_version: version,
        ..AppSettings::default()
    };
    let function = only(
        &app_with(settings, [Echo::named("myAgent")]),
        "entityTrigger",
    );
    assert!(function.name().eq_ignore_ascii_case(name), "{function:?}");
    // .NET adds the client of the scheduler. Here the code of an entity needs none.
    assert_eq!(function.bindings().len(), 1);
}

#[test]
fn create_entity_trigger_sets_correct_name_and_bindings() {
    check_entity(AddressVersion::V2, "dafx-v2-myAgent");
}

#[test]
fn create_legacy_entity_trigger_sets_correct_name_and_bindings() {
    check_entity(AddressVersion::V1, "dafx-myAgent");
}

#[test]
fn create_http_trigger_sets_correct_name_route_and_defaults() {
    let app = app([Echo::named("myAgent")]);
    let functions = app.functions().unwrap();
    let http = functions
        .iter()
        .find(|one| one.name() == "http-myAgent")
        .unwrap();
    let kinds: Vec<_> = http.bindings().iter().map(|one| &one["type"]).collect();
    assert_eq!(kinds, ["httpTrigger", "http", "durableClient"]);
    assert_eq!(http.route(), Some("agents/myAgent/run"));
    let trigger = &http.bindings()[0];
    assert_eq!(trigger["methods"], json!(["POST"]));
    assert_eq!(trigger["authLevel"], "function");
}

#[test]
fn create_http_trigger_respects_custom_methods() {
    let health = only(&app([]), "httpTrigger");
    assert_eq!(health.bindings()[0]["methods"], json!(["GET"]));
}

struct Nothing;

impl ActivityHandler for Nothing {
    fn call(&self, _: ActivityCall) -> BoxFuture<'_, Result<Value, Fault>> {
        Box::pin(async { Ok(Value::Null) })
    }
}

#[test]
fn create_activity_trigger_sets_correct_name_and_bindings() {
    let mut app = app([]);
    app.tasks()
        .activity("dafx-MyExecutor", "", Nothing)
        .unwrap();
    let function = only(&app, "activityTrigger");
    assert_eq!(function.name(), "dafx-MyExecutor");
    assert_eq!(function.bindings()[0]["activity"], "dafx-MyExecutor");
}

#[test]
fn create_orchestration_trigger_sets_correct_name_and_bindings() {
    let mut app = app([]);
    app.tasks()
        .orchestration("dafx-MyWorkflow", "", Vec::<String>::new(), |_, input| {
            Ok(input)
        })
        .unwrap();
    let function = only(&app, "orchestrationTrigger");
    assert_eq!(function.name(), "dafx-MyWorkflow");
    assert_eq!(function.bindings().len(), 1);
}

#[test]
fn azure_functions_samples_enable_host_work_item_filtering_in_host_json() {
    let store = &host_json("app")["extensions"]["durableTask"]["storageProvider"];
    assert_eq!(store["workItemFilteringEnabled"], true);
}
