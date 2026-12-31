use agent_framework_azurefunctions::AppSettings;

use crate::host::{Echo, app_with};

#[test]
fn test_agent_function_app_exposes_migration_only_through_entity_operation() {
    let settings = AppSettings {
        health_check: false,
        mcp_tools: true,
        ..AppSettings::default()
    };
    let app = app_with(settings, [Echo::named("af-migration-agent")]);

    let functions = app.functions().unwrap();
    let with = |trigger: &str| {
        let found = functions.iter().filter(|one| one.trigger() == trigger);
        found.collect::<Vec<_>>()
    };

    let (routes, tools) = (with("httpTrigger"), with("mcpToolTrigger"));
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0].route(), Some("agents/af-migration-agent/run"));
    assert_eq!(routes[0].bindings()[0]["methods"][0], "POST");
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].bindings()[0]["toolName"], "af-migration-agent");
    let entities = with("entityTrigger");
    assert_eq!(entities.len(), 1);
    assert_eq!(
        entities[0].bindings()[0]["entityName"],
        "dafx-af-migration-agent"
    );
    for function in routes.into_iter().chain(tools) {
        let text = function.json().to_string().to_lowercase();
        assert!(!text.contains("migrate"), "{text}");
    }
}
