//! `core/tests/workflow/test_checkpoint_orchestrations_deserialization.py`

use agent_framework_core::types::Message;
use agent_framework_orchestrations::{HandoffAgentUserRequest, MagenticPlanReviewRequest};
use agent_framework_workflows::{DataValue, WorkflowData};

fn check<T: WorkflowData + PartialEq + std::fmt::Debug>(request: &T) {
    let saved = serde_json::to_string(&request.clone().into_value()).unwrap();
    let loaded: DataValue = serde_json::from_str(&saved).unwrap();
    assert!(loaded.is::<T>());
    assert_eq!(&loaded.get::<T>().unwrap(), request);
}

#[test]
fn test_restricted_decode_roundtrips_orchestration_requests() {
    check(&HandoffAgentUserRequest {
        agent_response: Message::assistant("handoff response").into(),
    });
    check(&MagenticPlanReviewRequest {
        plan: Message::assistant("review this plan"),
        current_progress: None,
        is_stalled: false,
    });
}
