//! An agent that fails stops the workflow: no action after it runs.

use agent_framework_core::AgentExt as _;
use agent_framework_core::types::{AgentResponse, Content, Error, ErrorContent, Message, Role};
use agent_framework_declarative::WorkflowFactory;
use agent_framework_workflows::Workflow;

use crate::support::agents::Scripted;
use crate::support::flow::{Flow, Ran};

const FOLLOWUP: &str = include_str!("../samples/workflows/dotnet/AgentFailureFollowup.yaml");
const QUIET: &str = include_str!("../samples/workflows/dotnet/AgentFailureNoAutoSend.yaml");

/// The code and the message of an error in an answer.
fn failed(message: &str, code: Option<&str>) -> Content {
    Content::from(ErrorContent {
        message: Some(message.to_owned()),
        error_code: code.map(str::to_owned),
        ..ErrorContent::default()
    })
}

fn workflow(yaml: &str, contents: Vec<Content>) -> Workflow {
    let agent = Scripted::new(move |_| {
        let message = Message::new(Role::ASSISTANT, contents.clone());
        Ok(AgentResponse::from(message))
    });
    build(yaml, &agent)
}

fn build(yaml: &str, agent: &std::sync::Arc<Scripted>) -> Workflow {
    let factory = WorkflowFactory::new().shared_agent("TestAgent", agent.shared());
    factory.workflow_from_yaml(yaml).unwrap()
}

async fn run(workflow: Workflow) -> Result<Ran, Error> {
    Flow::from(workflow)
        .try_run("Test input message".to_owned())
        .await
}

/// The error of a workflow that must fail.
async fn error(yaml: &str, contents: Vec<Content>) -> String {
    let error = run(workflow(yaml, contents)).await.err().unwrap();
    error.to_string()
}

#[tokio::test]
async fn error_content_response_fails_workflow_async() {
    for (message, code) in [
        ("Agent run failed.", "server_error"),
        ("I cannot help with that.", "Refusal"),
    ] {
        let error = error(FOLLOWUP, vec![failed(message, Some(code))]).await;
        assert!(
            error.contains(&format!("Agent 'TestAgent' failed [{code}]: {message}")),
            "{error}"
        );
    }
}

#[tokio::test]
async fn error_content_response_fails_workflow_when_auto_send_disabled_async() {
    let error = error(
        QUIET,
        vec![failed("Agent run failed.", Some("server_error"))],
    )
    .await;
    assert!(
        error.contains("[server_error]: Agent run failed."),
        "{error}"
    );
}

#[tokio::test]
async fn contentless_response_does_not_fail_workflow_async() {
    let ran = run(workflow(FOLLOWUP, Vec::new())).await.unwrap();
    assert_eq!(ran.outputs(), ["AFTER_AGENT"]);
}

#[tokio::test]
async fn thrown_exception_fails_workflow_async() {
    let agent = Scripted::failing("Simulated transport failure");
    let error = run(build(FOLLOWUP, &agent)).await.err().unwrap();
    assert!(
        error.to_string().contains("Simulated transport failure"),
        "{error}"
    );
}

#[tokio::test]
async fn successful_response_completes_workflow_async() {
    let ran = run(workflow(FOLLOWUP, vec![Content::text("All good.")]))
        .await
        .unwrap();
    assert_eq!(ran.outputs(), ["All good.", "AFTER_AGENT"]);
}

/// The caller of the workflow as an agent gets the error itself. .NET puts it into the answer when a switch is on.
#[tokio::test]
async fn failed_response_surfaces_error_to_hosted_agent_async() {
    let workflow = workflow(
        FOLLOWUP,
        vec![failed("Something went wrong.", Some("server_error"))],
    );
    let error = workflow
        .as_agent()
        .build()
        .unwrap()
        .run("Test input message")
        .await
        .unwrap_err();
    let error = error.to_string();
    assert!(
        error.contains("'TestAgent' failed [server_error]: Something went wrong."),
        "{error}"
    );
}

#[tokio::test]
async fn specific_error_takes_precedence_over_generic_fallback_async() {
    let contents = vec![
        failed("The agent run failed.", None),
        failed("Rate limit exceeded for deployment.", Some("rate_limit")),
    ];
    let error = error(FOLLOWUP, contents).await;
    assert!(
        error.contains("[rate_limit]: Rate limit exceeded for deployment."),
        "{error}"
    );
    assert!(!error.contains("The agent run failed."), "{error}");
}
