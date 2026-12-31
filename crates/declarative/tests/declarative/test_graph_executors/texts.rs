mod test_factory_template_interpolation {
    use agent_framework_testkit::in_time;
    use serde_json::{Value, json};

    use crate::support::flow::Flow;

    #[tokio::test]
    async fn test_factory_interpolates_only_authored_tokens() {
        let cases = [
            (
                json!({"a": "{Local.b}", "b": "B"}),
                "{Local.a}|{Local.b}",
                "{Local.b}|B",
            ),
            (
                json!({"a": "prefix {Local.a}"}),
                "{Local.a}|{Local.a}",
                "prefix {Local.a}|prefix {Local.a}",
            ),
            (
                json!({"a": "{Local.b}/{Local.b}", "b": "B"}),
                "{Local.a}|{Local.b}|{Local.b}",
                "{Local.b}/{Local.b}|B|B",
            ),
            (
                json!({"a": "{Local.missing}"}),
                "{Local.a}|{Local.missing}",
                "{Local.missing}|",
            ),
            (
                json!({"a": ["{Local.b}"], "b": "B"}),
                "{Local.a}|{Local.b}",
                "[\"{Local.b}\"]|B",
            ),
            (
                json!({"a": {"text": "{Local.b}"}, "b": "B"}),
                "{Local.a}|{Local.b}",
                "{\"text\":\"{Local.b}\"}|B",
            ),
            (json!({"a": "safe"}), "{Local.a}|{Local.a}", "safe|safe"),
            (
                json!({"a": "{Local.b}", "b": "B"}),
                "{Local.b}|{Local.a}",
                "B|{Local.b}",
            ),
            (
                json!({"a": "{Local.b}", "b": "B"}),
                "{Local.a}",
                "{Local.b}",
            ),
            (json!({}), "{Local.missing}|done", "|done"),
            (json!({"a": null, "b": "B"}), "{Local.a}|{Local.b}", "|B"),
            (json!({"a": false}), "{Local.a}|{Local.a}", "false|false"),
            (json!({"a": 0}), "{Local.a}|{Local.a}", "0|0"),
            (
                json!({"a": "文本"}),
                "{Local.a}|{Ctrl+C}|{foo-bar}",
                "文本|{Ctrl+C}|{foo-bar}",
            ),
            (
                json!({"a": "\\1\\g<1>"}),
                "{Local.a}|{Local.a}",
                "\\1\\g<1>|\\1\\g<1>",
            ),
            (
                json!({"a": "文本"}),
                "{{Local.a}}|{}|{Local. a}",
                "{文本}|{}|{Local. a}",
            ),
        ];
        for (local, template, expected) in cases {
            for activity in [json!(template), json!({"text": template})] {
                let set = |(name, value): (&String, &Value)| json!({"kind": "SetVariable", "variable": format!("Local.{name}"), "value": value});
                let mut actions: Vec<Value> = local.as_object().unwrap().iter().map(set).collect();
                actions.push(json!({"kind": "SendActivity", "activity": activity}));
                let flow = Flow::of(actions.into());
                assert_eq!(flow.run(json!({})).await.outputs(), [expected]);
                let streamed = flow.workflow.run(json!({})).stream();
                let streamed = in_time(streamed.finish()).await.unwrap();
                assert_eq!(streamed.outputs::<String>(), [expected]);
            }
        }
    }
}
