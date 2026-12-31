//! The definitions that Microsoft gives as examples. `own/samples.rs` runs them.

use agent_framework_declarative::{Value, WorkflowDefinition, WorkflowFactory, from_yaml};

const SAMPLES: [(&str, &str); 5] = [
    (
        "CustomerSupport",
        include_str!("../samples/workflows/CustomerSupport.yaml"),
    ),
    (
        "DeepResearch",
        include_str!("../samples/workflows/DeepResearch.yaml"),
    ),
    (
        "Marketing",
        include_str!("../samples/workflows/Marketing.yaml"),
    ),
    (
        "MathChat",
        include_str!("../samples/workflows/MathChat.yaml"),
    ),
    (
        "McpDocsResearch",
        include_str!("../samples/workflows/McpDocsResearch.yaml"),
    ),
];

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value.get(name).and_then(Value::as_table).unwrap_or(&[])
}

/// The kinds of these actions and of all actions in them. An action without a kind fails.
fn collect<'a>(actions: &'a [Value], kinds: &mut Vec<&'a str>) {
    for action in actions {
        kinds.push(action.get("kind").and_then(Value::as_text).unwrap());
        for name in ["actions", "elseActions", "thenActions"] {
            collect(list(action, name), kinds);
        }
        for name in ["conditions", "cases"] {
            for branch in list(action, name) {
                collect(list(branch, "actions"), kinds);
            }
        }
    }
}

fn check(test: impl Fn(&str, &Value)) {
    for (name, yaml) in SAMPLES {
        test(name, &from_yaml(yaml).unwrap());
    }
}

fn actions(sample: &Value) -> &[Value] {
    list(sample.get("trigger").unwrap(), "actions")
}

mod test_workflow_sample_parsing {
    use super::{Value, actions, check, collect};

    #[test]
    fn test_sample_yaml_is_valid() {
        check(|name, sample| {
            let kind = sample.get("kind").and_then(Value::as_text);
            assert_eq!(kind, Some("Workflow"), "{name}");
        });
    }

    #[test]
    fn test_sample_has_trigger() {
        check(|name, sample| {
            let trigger = sample.get("trigger").and_then(Value::as_record);
            assert!(trigger.is_some(), "{name}");
        });
    }

    #[test]
    fn test_sample_has_actions() {
        check(|name, sample| assert_ne!(actions(sample).len(), 0, "{name}"));
    }

    #[test]
    fn test_sample_actions_have_kind() {
        check(|_, sample| collect(actions(sample), &mut Vec::new()));
    }
}

mod test_workflow_definition_parsing {
    use super::{SAMPLES, WorkflowDefinition, actions, check, collect};

    #[test]
    fn test_extract_actions_from_sample() {
        check(|name, sample| {
            let mut kinds = Vec::new();
            collect(actions(sample), &mut kinds);
            assert!(kinds.contains(&"InvokeAzureAgent"), "{name}");
        });
    }

    #[test]
    fn test_extract_agent_names_from_sample() {
        let expected: [&[&str]; 5] = [
            &[
                "SelfServiceAgent",
                "TicketEscalationAgent",
                "TicketResolutionAgent",
                "TicketRoutingAgent",
                "TicketingAgent",
                "WindowsSupportAgent",
            ],
            &[
                "ManagerAgent",
                "PlannerAgent",
                "ResearchAgent",
                "SummaryAgent",
            ],
            &["AnalystAgent", "EditorAgent", "WriterAgent"],
            &["StudentAgent", "TeacherAgent"],
            &[
                "CitationReviewerAgent",
                "MicrosoftLearnAgent",
                "QueryPlannerAgent",
            ],
        ];
        for ((name, yaml), expected) in SAMPLES.into_iter().zip(expected) {
            let definition = WorkflowDefinition::from_yaml(yaml).unwrap();
            let names: Vec<&str> = definition.called_agents().into_iter().collect();
            assert_eq!(names, expected, "{name}");
        }
    }
}

mod test_handler_coverage {
    use super::{SAMPLES, WorkflowFactory};

    /// An action of a kind without code is an error when the workflow is built.
    #[test]
    fn test_executors_exist_for_sample_actions() {
        for (name, yaml) in SAMPLES {
            let workflow = WorkflowFactory::new().workflow_from_yaml(yaml);
            assert!(workflow.is_ok(), "{name}: {workflow:?}");
        }
    }
}
