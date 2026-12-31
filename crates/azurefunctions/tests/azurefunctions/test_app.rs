mod test_agent_entity_operations;
mod test_agent_function_app_error_paths;
mod test_agent_function_app_init;
mod test_agent_function_app_setup;
mod test_agent_function_app_subworkflow;
mod test_agent_function_app_subworkflow_hitl;
mod test_agent_function_app_workflow;
mod test_error_handling;
mod test_get_agent;
mod test_http_run_route;
mod test_incoming_request_parsing;
mod test_mcp_tool_endpoint;
mod test_state_reader_integration;
mod test_wait_for_response_and_correlation_id;
mod test_workflow_orchestration_scoping;
mod test_workflow_run_route;
mod test_workflow_status_output_encoding;
mod test_workflow_status_route;

use agent_framework_azurefunctions::{AgentCall, HttpRequest, Refusal, WorkflowCall};
use http::Method;
use serde_json::Value;

const LIMIT: usize = 1024 * 1024;

fn request() -> HttpRequest {
    HttpRequest::new(
        Method::POST,
        "https://example.test/api/agents/MockAgent/run",
    )
}

fn json_request(body: &Value) -> HttpRequest {
    request()
        .with_header("Content-Type", "application/json")
        .with_body(body.to_string())
}

fn read(request: &HttpRequest) -> Result<AgentCall, Refusal> {
    AgentCall::read(request, LIMIT)
}

/// A request that starts a workflow, with this value of the query.
fn workflow(name: &str, value: Option<&str>) -> HttpRequest {
    let request = request().with_body("{}");
    match value {
        Some(value) => request.with_query(name, value),
        None => request,
    }
}

fn read_workflow(
    request: &HttpRequest,
) -> Result<WorkflowCall, agent_framework_azurefunctions::RequestError> {
    WorkflowCall::read(request, LIMIT)
}
