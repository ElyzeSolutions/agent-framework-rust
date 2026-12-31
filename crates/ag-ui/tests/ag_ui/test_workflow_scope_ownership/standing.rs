//! A person who allows a tool for all later calls allows it for this person only.

use agent_framework_ag_ui::AgUiWorkflow;
use agent_framework_core::MiddlewareSet;
use agent_framework_harness::ToolApproval;
use agent_framework_harness::approval::always_approve_tool;

use crate::support::scopes::*;
use crate::support::*;

/// The answer of a person who allows all later calls of the tool.
fn always(question: &Value) -> Value {
    let request = content(&question["metadata"]["agent_framework"]["value"]);
    let yes = always_approve_tool(&request, None).expect("a question");
    answer(question["id"].clone(), &as_json(yes))
}

#[tokio::test]
async fn test_standing_approval_does_not_reach_another_scope() {
    for is_shared in [false, true] {
        let model = Recorded::new();
        let asks = MiddlewareSet::new().with_agent(ToolApproval::new());
        let agent = model.builder().middleware(asks).build().unwrap();
        let source = if is_shared {
            AgUiWorkflow::new(workflow_of(agent))
        } else {
            AgUiWorkflow::per_thread(move |_| Ok(workflow_of(agent.clone())))
        };
        let app = app(source, Mode::Authorization);
        let first = say_as(&app, "alice", "thread-a", "invoke:ALICE_FIRST").await;
        let questions = interrupts_in(&first);
        assert_eq!(len(&questions), 1);
        let answers = json!({"messages": [], "resume": [always(&questions[0])]});
        no_error(&post_with(&app, "alice", "thread-a", &answers).await);
        // The rule of Alice skips the next question.
        let repeated = say_as(&app, "alice", "thread-a", "invoke:ALICE_SECOND").await;
        is_over(&repeated);
        let bob = say_as(&app, "bob", "thread-b", "invoke:BOB_ONLY").await;
        assert_eq!(model.executed.all(), ["ALICE_FIRST", "ALICE_SECOND"]);
        if is_shared {
            is_conflict(&bob);
        } else {
            assert_eq!(len(&interrupts_in(&bob)), 1);
        }
    }
}
