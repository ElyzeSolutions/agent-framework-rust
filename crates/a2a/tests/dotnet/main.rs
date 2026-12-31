//! Tests of the .NET projects `Microsoft.Agents.AI.A2A.UnitTests` and `Microsoft.Agents.AI.Hosting.A2A.UnitTests` for behavior that no
//! Python test covers.
#![cfg(test)]

#[path = "../common/events.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod events;
#[path = "../common/fake_agent.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod fake_agent;
#[path = "../common/http.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod http;
#[path = "../common/keeper.rs"]
mod keeper;
#[path = "../common/kind.rs"]
mod kind;
#[path = "../common/logs.rs"]
mod logs;
#[path = "../common/remote.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod remote;
#[path = "../common/site.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod site;

mod a2a_agent_handler_tests;
mod a2a_agent_session_tests;
mod a2a_agent_task_extensions_tests;
mod a2a_agent_tests;
mod a2a_card_resolver_extensions_tests;
mod a2a_client_extensions_tests;
mod a2a_continuation_token_tests;
mod a2a_endpoint_route_builder_extensions_tests;
mod a2a_server_service_collection_extensions_tests;
mod a2aai_content_extensions_tests;
mod agent_card_extensions_tests;
mod agent_run_mode_tests;
mod agent_task_status_extensions_tests;
mod isolation_key_scoped_task_store_tests;
