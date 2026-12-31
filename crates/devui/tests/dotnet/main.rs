//! Behavior that only the .NET version tests: the screen in a program, and one screen in front of several agent servers.
#![cfg(test)]

mod agent_entity_info_tests;
mod agent_framework_builder_extensions_tests;
mod aspire_dashboard_tracing_tests;
mod dev_ui_access_control_tests;
mod dev_ui_aggregator_hosted_service_tests;
mod dev_ui_extensions_tests;
mod dev_ui_integration_tests;
mod dev_ui_middleware_tests;
mod feature_usage_activation_tests;
mod front;
#[path = "../common/site.rs"]
mod site;
