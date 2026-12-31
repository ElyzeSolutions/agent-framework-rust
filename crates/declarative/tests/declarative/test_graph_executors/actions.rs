mod test_declarative_action_executor {
    use serde_json::json;

    use crate::support::flow::run;

    #[tokio::test]
    async fn test_set_value_executor() {
        let ran = run(json!([
            {"kind": "SetValue", "path": "Local.result", "value": "test value"},
            {"kind": "SendActivity", "activity": "next"},
        ]))
        .await;
        assert_eq!(ran.get("Local.result"), "test value");
        assert_eq!(ran.outputs(), ["next"]);
    }

    #[tokio::test]
    async fn test_send_activity_executor() {
        let ran = run(json!([{"kind": "SendActivity", "activity": {"text": "Hello, world!"}}]));
        assert_eq!(ran.await.outputs(), ["Hello, world!"]);
    }

    #[tokio::test]
    async fn test_foreach_init_with_source() {
        let ran = run(json!([
            {"kind": "SetValue", "path": "Local.items", "value": ["a", "b", "c"]},
            {
                "kind": "Foreach",
                "source": "=Local.items",
                "itemName": "item",
                "actions": [
                    {"kind": "SendActivity", "activity": "{Local.index}:{Local.item}"},
                    {"kind": "BreakLoop"},
                ],
                "indexName": "index",
            },
        ]));
        assert_eq!(ran.await.outputs(), ["0:a"]);
    }

    #[tokio::test]
    async fn test_foreach_init_empty() {
        let ran = run(json!([
            {
                "kind": "Foreach",
                "source": [],
                "itemName": "item",
                "actions": [{"kind": "SendActivity", "activity": "item"}],
            },
            {"kind": "SendActivity", "activity": "after"},
        ]));
        assert_eq!(ran.await.outputs(), ["after"]);
    }
}

mod test_human_input_executors {
    use serde_json::json;

    use crate::support::flow::{Flow, say};

    #[tokio::test]
    async fn test_question_executor() {
        let flow = Flow::of(json!([{
            "kind": "Question",
            "question": {"text": "What is your name?"},
            "variable": "Local.name",
            "default": "Anonymous",
        }]));
        let questions = flow.run(json!({})).await.questions();
        assert_eq!(questions.len(), 1);
        assert_eq!(questions[0].request_type, "question");
        assert_eq!(questions[0].message, "What is your name?");
        assert_eq!(questions[0].metadata["default_value"], "Anonymous");
        let ran = flow.answer(&questions[0].request_id, say("Alice")).await;
        assert_eq!(ran.get("Local.name"), "Alice");
    }
}

mod test_cancel_dialog_executors {
    use serde_json::json;

    use crate::support::flow::run;

    async fn ends(kind: &str) {
        let ran = run(json!([
            {"kind": "SendActivity", "activity": "before"},
            {"kind": kind},
            {"kind": "SendActivity", "activity": "after"},
        ]));
        assert_eq!(ran.await.outputs(), ["before"]);
    }

    #[tokio::test]
    async fn test_cancel_dialog_executor() {
        ends("CancelDialog").await;
    }

    #[tokio::test]
    async fn test_cancel_all_dialogs_executor() {
        ends("CancelAllDialogs").await;
    }
}
