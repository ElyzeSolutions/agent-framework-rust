//! .NET: `DynamicRequestPortTests.cs`.

use agent_framework_workflows::RunState;

use super::helpers::{asking, done, failed};

#[tokio::test]
async fn dynamic_request_port_rejects_wrong_payload_types_async() {
    let workflow = asking();
    done(workflow.run("Enter a name".to_owned())).await;
    let error = failed(workflow.resume().answer("asked", 7)).await;
    assert!(error.message().contains("asked"), "{error}");
    assert!(error.message().contains("string"), "{error}");
    let result = done(workflow.resume().answer("asked", "seven".to_owned())).await;
    assert_eq!(result.outputs::<String>(), ["Enter a name seven"]);
    assert_eq!(result.final_state(), Some(RunState::Idle));
}
