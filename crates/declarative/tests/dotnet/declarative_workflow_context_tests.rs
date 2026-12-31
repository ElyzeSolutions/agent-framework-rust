//! The options of a factory in each place of a definition.

use agent_framework_declarative::{FormulaLimits, WorkflowFactory};
use serde_json::json;

use crate::support::flow::Flow;

/// The limits count for each place of a formula. The workflow fails when it gets to the action, and nothing before is lost.
#[tokio::test]
async fn initialize_explicit_values() {
    let long = "Max(1, 2, 3, 4)";
    for action in [
        json!({"kind": "SetVariable", "variable": "Local.A", "value": format!("={long}")}),
        json!({"kind": "SetVariable", "variable": "Local.A", "value": {"rows": [format!("={long}")]}}),
        json!({"kind": "SendActivity", "activity": format!("Text {{{long}}}")}),
        json!({"kind": "If", "condition": format!("{long} = 4"), "then": []}),
        json!({"kind": "Foreach", "source": format!("=[{long}]"), "actions": [{"kind": "EndWorkflow"}]}),
        json!({"kind": "Question", "question": {"text": format!("={long}")}, "variable": "Local.A"}),
        json!({"kind": "AddConversationMessage", "content": [{"type": "Text", "value": format!("{{{long}}}")}]}),
    ] {
        for (limits, is_run) in [
            (FormulaLimits::default().depth(10).length(100), true),
            (FormulaLimits::default().depth(10).length(10), false),
            (FormulaLimits::default().depth(1), false),
        ] {
            let before = json!({"kind": "SendActivity", "activity": "before"});
            let definition = json!({"actions": [before, action]});
            let flow = Flow::with(WorkflowFactory::new().formula_limits(limits), definition);
            let ran = flow.try_run(json!({})).await;
            assert_eq!(ran.is_ok(), is_run, "{limits:?} {action}");
            if let Err(error) = ran {
                assert!(error.to_string().contains("more than"), "{error}");
            }
        }
    }
}
