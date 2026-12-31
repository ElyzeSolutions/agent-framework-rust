//! Small workflows from the first to the last action.

mod test_workflow_factory_execution {
    use agent_framework_core::AgentExt as _;
    use agent_framework_testkit::in_time;
    use serde_json::{Value, json};

    use crate::support::flow::{Flow, run};

    fn send(text: &str) -> Value {
        json!({"kind": "SendActivity", "activity": {"text": text}})
    }

    #[tokio::test]
    async fn test_execute_set_value_workflow() {
        let set = json!({"kind": "SetValue", "path": "Local.greeting", "value": "Hello"});
        let ran = Flow::of(json!([set, send("Done")]))
            .run(json!({"input": "test"}))
            .await;
        assert_eq!(ran.outputs(), ["Done"]);
        assert_eq!(ran.get("Local.greeting"), "Hello");
    }

    #[tokio::test]
    async fn test_execute_send_activity_workflow() {
        let flow = Flow::of(json!([send("Hello, world!")]));
        let ran = flow.run(json!({"input": "test"}));
        assert_eq!(ran.await.outputs(), ["Hello, world!"]);
    }

    #[tokio::test]
    async fn test_execute_foreach_workflow() {
        let ran = run(json!([{
            "kind": "Foreach",
            "source": ["apple", "banana", "cherry"],
            "itemName": "fruit",
            "actions": [send("processed")],
        }]));
        assert_eq!(ran.await.outputs(), ["processed"; 3]);
    }

    #[tokio::test]
    async fn test_execute_if_workflow() {
        let ran = run(json!([{
            "kind": "If",
            "condition": true,
            "then": [send("Condition was true")],
            "else": [send("Condition was false")],
        }]));
        assert_eq!(ran.await.outputs(), ["Condition was true"]);
    }

    #[tokio::test]
    async fn test_entry_join_executor_initializes_workflow_inputs() {
        let flow = Flow::of(json!([
            {"kind": "SetValue", "id": "get_age", "path": "Local.age", "value": "=inputs.age"},
            {
                "kind": "If",
                "id": "check_age",
                "condition": "=Local.age < 13",
                "then": [send("child")],
                "else": [send("adult")],
            },
        ]));
        assert_eq!(flow.run(json!({"age": 8})).await.outputs(), ["child"]);
        assert_eq!(flow.run(json!({"age": 25})).await.outputs(), ["adult"]);
    }

    #[tokio::test]
    async fn test_entry_join_executor_initializes_workflow_inputs_string() {
        let set = json!({"kind": "SetValue", "path": "Local.msg", "value": "=inputs.input"});
        let flow = Flow::of(json!([set, send("=Local.msg")]));
        let ran = flow.run("hello-world".to_owned()).await;
        assert_eq!(ran.outputs(), ["hello-world"]);
    }

    #[tokio::test]
    async fn test_as_agent_round_trip_with_last_message_text() {
        let flow = Flow::of(json!([
            {"kind": "SetVariable", "variable": "Local.echo", "value": "=System.LastMessageText"},
            send("=Local.echo"),
        ]));
        let agent = flow.workflow.as_agent().name("echo-agent").build().unwrap();
        let response = in_time(agent.run("Hello there")).await.unwrap();
        assert_eq!(response.text(), "Hello there");
    }

    #[tokio::test]
    async fn test_as_agent_continuation_preserves_prior_state() {
        let first = "=IsBlank(Local.marker)";
        let flow = Flow::of(json!([
            {"kind": "If", "condition": first, "then": [
                {"kind": "SetValue", "path": "Local.marker", "value": "=System.LastMessageText"},
            ]},
            send("=Concatenate(Local.marker, \"/\", System.LastMessageText, \"/\", inputs.input)"),
        ]));
        let agent = flow
            .workflow
            .as_agent()
            .name("continuation-agent")
            .build()
            .unwrap();
        let response = in_time(agent.run("turn-1-msg")).await.unwrap();
        assert_eq!(response.text(), "turn-1-msg/turn-1-msg/turn-1-msg");
        let response = in_time(agent.run("turn-2-msg")).await.unwrap();
        assert_eq!(response.text(), "turn-1-msg/turn-2-msg/turn-2-msg");
    }
}

mod test_display_name_metadata {
    use serde_json::json;

    use crate::support::flow::run;

    #[tokio::test]
    async fn test_action_with_display_name() {
        let ran = run(json!([
            {
                "kind": "SetValue",
                "id": "set_greeting",
                "displayName": "Set the greeting message",
                "path": "Local.greeting",
                "value": "Hello",
            },
            {
                "kind": "SendActivity",
                "id": "send_greeting",
                "displayName": "Send greeting to user",
                "activity": {"text": "Hello, world!"},
            },
        ]));
        assert_eq!(ran.await.outputs(), ["Hello, world!"]);
    }
}

mod test_workflow_factory_condition_group {
    use serde_json::{Value, json};

    use crate::support::flow::run;

    fn group(color: &str, otherwise: Value) -> Value {
        let case = |color: &str| {
            json!({
                "condition": format!("=Local.color = \"{color}\""),
                "actions": [{"kind": "SendActivity", "activity": {"text": format!("Color is {color}")}}],
            })
        };
        json!([
            {"kind": "SetValue", "path": "Local.color", "value": color},
            {
                "kind": "ConditionGroup",
                "conditions": [case("red"), case("blue")],
                "elseActions": otherwise,
            },
        ])
    }

    #[tokio::test]
    async fn test_condition_group_with_matching_condition() {
        let ran = run(group("red", Value::Null)).await;
        assert_eq!(ran.outputs(), ["Color is red"]);
    }

    #[tokio::test]
    async fn test_condition_group_with_else_actions() {
        let otherwise = json!([{"kind": "SendActivity", "activity": {"text": "Unknown color"}}]);
        assert_eq!(
            run(group("green", otherwise)).await.outputs(),
            ["Unknown color"]
        );
    }
}

mod test_workflow_factory_multiple_action_types {
    use serde_json::json;

    use crate::support::flow::run;

    #[tokio::test]
    async fn test_set_multiple_variables() {
        let ran = run(json!([
            {"kind": "SetMultipleVariables", "variables": [
                {"path": "Local.a", "value": 1},
                {"path": "Local.b", "value": 2},
                {"path": "Local.c", "value": 3},
            ]},
            {"kind": "SendActivity", "activity": {"text": "Done"}},
        ]))
        .await;
        assert_eq!(ran.outputs(), ["Done"]);
        assert_eq!(*ran.get("Local"), json!({"a": 1, "b": 2, "c": 3}));
    }
}

mod test_renamed_alias_kinds_are_unknown {
    use agent_framework_testkit::Logs;
    use serde_json::{Value, json};

    use crate::support::flow::Flow;

    async fn skips(kind: &str, action: Value) {
        let logs = Logs::start();
        let send = json!({"id": "target", "kind": "SendActivity", "activity": {"text": "Done"}});
        let flow = Flow::of(json!([send, action]));
        let warnings = logs.warnings();
        assert_eq!(warnings.len(), 1);
        assert!(
            warnings[0].contains("unknown") && warnings[0].contains(kind),
            "{warnings:?}"
        );
        assert_eq!(flow.run(json!({})).await.outputs(), ["Done"]);
    }

    #[tokio::test]
    async fn test_switch_kind_is_unknown() {
        let send = json!({"kind": "SendActivity", "activity": {"text": "Color is red"}});
        let cases = json!([{"match": "red", "actions": [send]}]);
        skips(
            "Switch",
            json!({"kind": "Switch", "value": "=Local.color", "cases": cases}),
        )
        .await;
    }

    #[tokio::test]
    async fn test_goto_kind_is_unknown() {
        skips("Goto", json!({"kind": "Goto", "target": "target"})).await;
    }
}
