use agent_framework_azurefunctions::{
    AppSettings, FunctionApp, FunctionDefinition, WorkflowOptions, host_json,
};
use agent_framework_core::BoxFuture;
use agent_framework_durable::AddressVersion;
use agent_framework_durable::worker::{ActivityCall, ActivityHandler, Fault};
use agent_framework_workflows::{Workflow, WorkflowBuilder};
use serde_json::{Value, json};

use crate::host::{Echo, app, app_with};
use crate::stage::{Notes, echo, echoing};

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

fn tool_of(make: impl Fn() -> Workflow + Send + Sync + 'static) -> FunctionDefinition {
    let mut app = app([]);
    let options = WorkflowOptions {
        mcp_tool: true,
        ..WorkflowOptions::default()
    };
    app.add_workflow_with(move || Ok(make()), options).unwrap();
    only(&app, "mcpToolTrigger")
}

#[test]
fn create_workflow_mcp_tool_trigger_sets_correct_name_and_bindings() {
    let tool = tool_of(|| {
        let start = echo("start", &Notes::default());
        let build = WorkflowBuilder::new(&start).name("Translate");
        build.description("Translate text").build().unwrap()
    });
    assert_eq!(tool.name(), "mcptool-Translate");
    let [trigger, client] = tool.bindings() else {
        panic!("the trigger and the client of the scheduler: {tool:?}");
    };
    assert_eq!(trigger["toolName"], "Translate");
    assert_eq!(trigger["description"], "Translate text");
    let properties: Value =
        serde_json::from_str(trigger["toolProperties"].as_str().unwrap()).unwrap();
    let [input] = properties.as_array().unwrap().as_slice() else {
        panic!("only the input: {properties}");
    };
    assert_eq!(input["propertyName"], "input");
    assert_eq!(input["isRequired"], true);
    assert_eq!(client["type"], "durableClient");
}

#[test]
fn create_workflow_mcp_tool_trigger_uses_default_description_when_null() {
    let tool = tool_of(echoing("MyWorkflow"));
    let description = &tool.bindings()[0]["description"];
    assert_eq!(description, "Run the MyWorkflow workflow");
}
