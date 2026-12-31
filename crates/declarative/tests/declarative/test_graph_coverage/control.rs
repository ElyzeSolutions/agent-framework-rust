mod test_control_flow_coverage {
    use serde_json::{Value, json};

    use crate::support::flow::{Ran, after, run};

    fn send(text: &str) -> Value {
        json!({"kind": "SendActivity", "activity": text})
    }

    /// A loop over these items with this body, and the texts of the whole run.
    async fn each(items: Value, body: Value) -> Vec<String> {
        let repeat = json!({
            "kind": "Foreach",
            "source": "=Local.data",
            "itemName": "item",
            "indexName": "idx",
            "actions": body,
        });
        let actions = json!([repeat, send("end")]);
        run(after(json!({"Local.data": items}), actions))
            .await
            .outputs()
    }

    async fn ends(kind: &str) {
        assert_eq!(
            run(json!([{"kind": kind}, send("never")])).await.outputs(),
            [""; 0]
        );
    }

    /// Runs a group with these conditions. Each branch shows its number.
    async fn group(x: i64, conditions: Value) -> Vec<String> {
        let conditions = conditions.as_array().unwrap().iter().enumerate();
        let conditions: Vec<Value> = conditions
            .map(|(index, one)| json!({"condition": one, "actions": [send(&index.to_string())]}))
            .collect();
        let action = json!({"kind": "ConditionGroup", "conditions": conditions, "elseActions": [send("else")]});
        run(after(json!({"Local.x": x}), json!([action])))
            .await
            .outputs()
    }

    async fn check(flag: bool) -> Ran {
        let action = json!({
            "kind": "If",
            "condition": "=Local.flag",
            "then": [send("then")],
            "else": [send("else")],
        });
        run(after(json!({"Local.flag": flag}), json!([action]))).await
    }

    #[tokio::test]
    async fn test_foreach_with_source() {
        let body = json!([send("{Local.idx}:{Local.item}"), {"kind": "BreakLoop"}]);
        assert_eq!(each(json!([10, 20, 30]), body).await, ["0:10", "end"]);
    }

    #[tokio::test]
    async fn test_foreach_next_continues_iteration() {
        let body = json!([send("{Local.idx}:{Local.item}")]);
        assert_eq!(
            each(json!(["a", "b", "c"]), body).await,
            ["0:a", "1:b", "2:c", "end"]
        );
    }

    #[tokio::test]
    async fn test_join_executor_accepts_condition_result() {
        // Without an `else`, the condition itself tells the next action to go on.
        let ran = run(json!([
            {"kind": "If", "condition": false, "then": [send("then")]},
            send("after"),
        ]));
        assert_eq!(ran.await.outputs(), ["after"]);
    }

    #[tokio::test]
    async fn test_break_loop_executor() {
        let body = json!([{"kind": "BreakLoop"}]);
        assert_eq!(each(json!([1, 2]), body).await, ["end"]);
    }

    #[tokio::test]
    async fn test_continue_loop_executor() {
        let body = json!([send("{Local.item}"), {"kind": "ContinueLoop"}, send("never")]);
        assert_eq!(each(json!([1, 2]), body).await, ["1", "2", "end"]);
    }

    #[tokio::test]
    async fn test_foreach_next_no_loop_state() {
        // A jump into the body of a loop that never began.
        let body = json!([{"kind": "SendActivity", "id": "body", "activity": "body"}]);
        let ran = run(json!([
            {"kind": "GotoAction", "target": "body"},
            {"kind": "Foreach", "id": "each", "source": ["a", "b"], "actions": body},
            send("end"),
        ]));
        assert_eq!(ran.await.outputs(), ["body", "end"]);
    }

    #[tokio::test]
    async fn test_foreach_next_loop_complete() {
        let actions = json!([{"kind": "Foreach", "id": "loop_id", "source": ["a", "b"], "actions": [send("x")]}]);
        let ran = run(actions).await;
        assert_eq!(ran.outputs(), ["x", "x"]);
        // The items of the loop do not stay in the state.
        let place = ran.get("_declarative_loop_state.loop_id_init");
        assert_eq!(place, &Value::Null);
    }

    #[tokio::test]
    async fn test_foreach_next_handle_break_control() {
        let stop = json!({"kind": "If", "condition": "=Local.item = \"b\"", "then": [{"kind": "BreakLoop"}]});
        let body = json!([stop, send("{Local.item}")]);
        assert_eq!(each(json!(["a", "b", "c"]), body).await, ["a", "end"]);
    }

    #[tokio::test]
    async fn test_foreach_next_handle_continue_control() {
        let skip = json!({"kind": "If", "condition": "=Local.item = \"b\"", "then": [{"kind": "ContinueLoop"}]});
        let body = json!([skip, send("{Local.item}")]);
        assert_eq!(each(json!(["a", "b", "c"]), body).await, ["a", "c", "end"]);
    }

    #[tokio::test]
    async fn test_end_workflow_executor() {
        ends("EndWorkflow").await;
    }

    #[tokio::test]
    async fn test_end_conversation_executor() {
        ends("EndConversation").await;
    }

    #[tokio::test]
    async fn test_condition_group_evaluator_first_match() {
        let conditions = json!(["=Local.x > 20", "=Local.x > 5", "=Local.x > 0"]);
        assert_eq!(group(10, conditions).await, ["1"]);
    }

    #[tokio::test]
    async fn test_condition_group_evaluator_no_match() {
        assert_eq!(
            group(0, json!(["=Local.x > 10", "=Local.x > 5"])).await,
            ["else"]
        );
    }

    #[tokio::test]
    async fn test_condition_group_evaluator_boolean_true_condition() {
        assert_eq!(group(0, json!([false, true])).await, ["1"]);
    }

    #[tokio::test]
    async fn test_if_condition_evaluator_true() {
        assert_eq!(check(true).await.outputs(), ["then"]);
    }

    #[tokio::test]
    async fn test_if_condition_evaluator_false() {
        assert_eq!(check(false).await.outputs(), ["else"]);
    }
}
