//! Workflows of several actions, their nodes and their state.

mod test_graph_based_workflow_execution {
    use serde_json::json;

    use crate::support::flow::run;

    #[tokio::test]
    async fn test_simple_sequential_workflow() {
        let ran = run(json!([
            {"kind": "SendActivity", "id": "greet", "activity": {"text": "Hello!"}},
            {"kind": "SetValue", "id": "set_count", "path": "Local.count", "value": 1},
            {"kind": "SendActivity", "id": "done", "activity": {"text": "Done!"}},
        ]));
        assert_eq!(ran.await.outputs(), ["Hello!", "Done!"]);
    }

    #[tokio::test]
    async fn test_workflow_with_conditional() {
        let ran = run(json!([
            {"kind": "SetValue", "id": "set_flag", "path": "Local.flag", "value": true},
            {
                "kind": "If",
                "id": "check_flag",
                "condition": "=Local.flag",
                "then": [{"kind": "SendActivity", "id": "say_yes", "activity": {"text": "Flag is true!"}}],
                "else": [{"kind": "SendActivity", "id": "say_no", "activity": {"text": "Flag is false!"}}],
            },
        ]));
        assert_eq!(ran.await.outputs(), ["Flag is true!"]);
    }

    #[tokio::test]
    async fn test_workflow_with_foreach_loop() {
        let ran = run(json!([
            {"kind": "SetValue", "id": "set_items", "path": "Local.items", "value": ["a", "b", "c"]},
            {
                "kind": "Foreach",
                "id": "process_items",
                "source": "=Local.items",
                "itemName": "item",
                "actions": [{"kind": "SendActivity", "id": "show_item", "activity": {"text": "=Local.item"}}],
            },
        ]));
        assert_eq!(ran.await.outputs(), ["a", "b", "c"]);
    }

    #[tokio::test]
    async fn test_foreach_multi_action_body_runs_sequentially() {
        let ran = run(json!([
            {"kind": "SetValue", "id": "set_items", "path": "Local.items", "value": ["A", "B"]},
            {
                "kind": "Foreach",
                "id": "loop",
                "source": "=Local.items",
                "itemName": "item",
                "actions": [
                    {"kind": "SendActivity", "id": "step_1", "activity": {"text": "=\"1-\" & Local.item"}},
                    {"kind": "SendActivity", "id": "step_2", "activity": {"text": "=\"2-\" & Local.item"}},
                    {"kind": "SendActivity", "id": "step_3", "activity": {"text": "=\"3-\" & Local.item"}},
                ],
            },
        ]));
        let expected = ["1-A", "2-A", "3-A", "1-B", "2-B", "3-B"];
        assert_eq!(ran.await.outputs(), expected);
    }

    #[tokio::test]
    async fn test_workflow_with_condition_group() {
        let say = |id: &str, text: &str| json!([{"kind": "SendActivity", "id": id, "activity": {"text": text}}]);
        let ran = run(json!([
            {"kind": "SetValue", "id": "set_level", "path": "Local.level", "value": 2},
            {
                "kind": "ConditionGroup",
                "id": "check_level",
                "conditions": [
                    {"condition": "=Local.level = 1", "actions": say("level_1", "Level 1")},
                    {"condition": "=Local.level = 2", "actions": say("level_2", "Level 2")},
                ],
                "elseActions": say("default", "Other level"),
            },
        ]));
        assert_eq!(ran.await.outputs(), ["Level 2"]);
    }
}

mod test_workflow_factory {
    use agent_framework_declarative::WorkflowFactory;
    use serde_json::json;

    use crate::support::flow::{Flow, after, run};

    #[tokio::test]
    async fn test_concatenation_arguments() {
        let cases = [
            (r#""hello", " world""#, "hello world"),
            (r#""", """#, ""),
            (r#""a""b", "c""#, "a\"bc"),
            (r#""""", """""#, "\"\""),
            (r#""a" & "b", "c""#, "abc"),
            (r#""a" & Local.word & "b", "c""#, "aWORDbc"),
            (r#""a,b(c)", "d""#, "a,b(c)d"),
            (r#""a"",b(c)", "d""#, "a\",b(c)d"),
            (r#""路径", "与文本""#, "路径与文本"),
            (r#""a\b", "c""#, "a\\bc"),
            (r#"Local.word, "!""#, "WORD!"),
            (r#"Concatenate("a""b", "c"), "d""#, "a\"bcd"),
            (r#"MessageText(Local.messages), "!""#, "hello!"),
            (r#"Local.missing, "!""#, "!"),
        ];
        for function in ["Concat", "Concatenate"] {
            for (arguments, expected) in cases {
                let formula = format!("={function}({arguments})");
                let send =
                    json!([{"kind": "SendActivity", "id": "send", "activity": {"text": formula}}]);
                let variables = json!({"Local.word": "WORD", "Local.messages": [{"role": "user", "text": "hello"}]});
                let expected: &[&str] = if expected.is_empty() {
                    &[]
                } else {
                    &[expected]
                };
                let ran = run(after(variables, send)).await;
                assert_eq!(ran.outputs(), expected, "{formula}");
            }
        }
    }

    #[test]
    fn test_factory_creates_workflow() {
        let yaml = "
name: test_workflow
actions:
  - kind: SendActivity
    id: greet
    activity:
      text: Hello from graph mode!
  - kind: SetValue
    id: set_val
    path: Local.result
    value: 42
";
        let workflow = WorkflowFactory::new().workflow_from_yaml(yaml).unwrap();
        assert_eq!(workflow.name(), "test_workflow");
        let flow = Flow::from(workflow);
        assert_eq!(flow.ids()[1..], ["greet", "set_val"]);
    }

    #[tokio::test]
    async fn test_workflow_execution() {
        let yaml = "
name: graph_execution_test
actions:
  - kind: SendActivity
    id: start
    activity:
      text: Starting workflow
  - kind: SetValue
    id: set_message
    path: Local.message
    value: Hello World
  - kind: SendActivity
    id: end
    activity:
      text: Workflow complete
";
        let workflow = WorkflowFactory::new().workflow_from_yaml(yaml).unwrap();
        let ran = Flow::from(workflow).run(json!({})).await;
        assert_eq!(ran.outputs(), ["Starting workflow", "Workflow complete"]);
        assert_eq!(ran.get("Local.message"), "Hello World");
    }
}

mod test_graph_workflow_checkpointing {
    use serde_json::json;

    use crate::support::flow::Flow;

    #[test]
    fn test_workflow_has_multiple_executors() {
        let flow = Flow::of(json!([
            {"kind": "SetValue", "id": "step1", "path": "Local.a", "value": 1},
            {"kind": "SetValue", "id": "step2", "path": "Local.b", "value": 2},
            {"kind": "SetValue", "id": "step3", "path": "Local.c", "value": 3},
        ]));
        assert_eq!(flow.ids().len(), 4);
        assert_eq!(flow.ids()[1..], ["step1", "step2", "step3"]);
    }

    #[test]
    fn test_workflow_executor_connectivity() {
        let flow = Flow::of(json!([
            {"kind": "SendActivity", "id": "a", "activity": {"text": "A"}},
            {"kind": "SendActivity", "id": "b", "activity": {"text": "B"}},
            {"kind": "SendActivity", "id": "c", "activity": {"text": "C"}},
        ]));
        assert_eq!(flow.ids().len(), 4);
        let edges = flow.edges();
        assert!(edges.contains(&("a", "b")) && edges.contains(&("b", "c")));
    }
}

mod test_graph_workflow_visualization {
    use serde_json::json;

    use crate::support::flow::Flow;

    #[test]
    fn test_workflow_can_be_built() {
        let flow = Flow::of(json!([
            {"kind": "SendActivity", "id": "intro", "activity": {"text": "Starting"}},
            {
                "kind": "If",
                "id": "branch",
                "condition": "=true",
                "then": [{"kind": "SendActivity", "id": "then_msg", "activity": {"text": "Then branch"}}],
                "else": [{"kind": "SendActivity", "id": "else_msg", "activity": {"text": "Else branch"}}],
            },
            {"kind": "SendActivity", "id": "outro", "activity": {"text": "Done"}},
        ]));
        let ids = flow.ids();
        for id in ["intro", "then_msg", "else_msg", "outro"] {
            assert!(ids.contains(&id), "{id}");
        }
    }
}

mod test_graph_workflow_state_management {
    use serde_json::json;

    use crate::support::flow::run;

    #[tokio::test]
    async fn test_state_persists_across_executors() {
        let ran = run(json!([
            {"kind": "SetValue", "id": "set", "path": "Local.value", "value": "test_data"},
            {"kind": "SendActivity", "id": "send", "activity": {"text": "=Local.value"}},
        ]));
        assert_eq!(ran.await.outputs(), ["test_data"]);
    }

    #[tokio::test]
    async fn test_multiple_variables() {
        let ran = run(json!([
            {"kind": "SetValue", "id": "set_a", "path": "Local.a", "value": "Hello"},
            {"kind": "SetValue", "id": "set_b", "path": "Local.b", "value": "World"},
            {"kind": "SendActivity", "id": "send", "activity": {"text": "=Local.a"}},
        ]));
        let ran = ran.await;
        assert_eq!(ran.outputs(), ["Hello"]);
        assert_eq!(ran.get("Local.b"), "World");
    }
}
