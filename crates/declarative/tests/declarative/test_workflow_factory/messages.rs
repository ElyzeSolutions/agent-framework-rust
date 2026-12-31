//! Messages as the input of a workflow.

mod test_workflow_factory_message_input {
    use std::sync::Arc;

    use agent_framework_core::types::Message;
    use agent_framework_declarative::WorkflowFactory;
    use agent_framework_testkit::in_time;
    use agent_framework_workflows::{CheckpointStorage as _, InMemoryCheckpointStorage};
    use serde_json::{Value, json};

    use crate::support::flow::{Flow, STATE, say};

    fn received() -> Flow {
        Flow::of(json!([{"kind": "SendActivity", "activity": {"text": "received"}}]))
    }

    #[tokio::test]
    async fn test_entry_join_executor_initializes_workflow_inputs_message() {
        let ran = received()
            .run(Message::user("25").with_id("message-25"))
            .await;
        assert_eq!(ran.outputs(), ["received"]);
        assert_eq!(ran.get("Inputs.input"), "25");
        assert_eq!(
            *ran.get("System.LastMessage"),
            json!({"Text": "25", "Id": "message-25"})
        );
        assert_eq!(ran.get("System.LastMessageText"), "25");
    }

    #[tokio::test]
    async fn test_message_input_resets_prior_run_state() {
        for is_streamed in [false, true] {
            let mark = |scope: &str| {
                let path = format!("{scope}.tenant_secret");
                json!({"kind": "SetValue", "path": path, "value": "first-conversation-only"})
            };
            let scopes = ["Local", "Workflow.Outputs", "Agent", "Custom"];
            let mut marks: Vec<Value> = scopes.iter().map(|scope| mark(scope)).collect();
            marks.push(json!({
                "kind": "AddConversationMessage",
                "conversationId": "=System.ConversationId",
                "content": [{"type": "Text", "value": "private history"}],
            }));
            let is_first = "=System.LastMessageText = \"first\"";
            let flow = Flow::of(json!([
                {"kind": "If", "condition": is_first, "then": marks},
                {"kind": "SendActivity", "activity": {"text": "received"}},
            ]));
            let first = flow.run(Message::user("first")).await;
            assert_eq!(first.get("Local.tenant_secret"), "first-conversation-only");
            let id = first
                .get("System.ConversationId")
                .as_str()
                .unwrap()
                .to_owned();
            let second = Message::user("second").with_id("second-message");
            if is_streamed {
                let run = flow.workflow.run(second);
                let run = run.storage(Arc::<InMemoryCheckpointStorage>::clone(&flow.storage));
                let result = in_time(run.stream().finish()).await.unwrap();
                assert_eq!(result.outputs::<String>(), ["received"]);
            } else {
                assert_eq!(flow.run(second).await.outputs(), ["received"]);
            }
            let last = flow
                .storage
                .latest(flow.workflow.name())
                .await
                .unwrap()
                .unwrap();
            let state = &last.state[STATE];
            let text = state.to_string();
            assert!(!text.contains("tenant_secret"), "{text}");
            assert!(!text.contains("private history"), "{text}");
            assert!(!text.contains(&id), "{text}");
            assert_eq!(
                state["Conversation"],
                json!({"messages": [], "history": []})
            );
            assert_eq!(state["Inputs"], json!({"input": "second"}));
            let system = &state["System"];
            let message = json!({"Text": "second", "Id": "second-message"});
            assert_eq!(system["LastMessage"], message);
            assert_eq!(system["LastMessageText"], "second");
            assert_eq!(system["LastMessageId"], "second-message");
        }
    }

    #[tokio::test]
    async fn test_message_input_checkpoint_restores_state_ids() {
        for restore_with_responses in [false, true] {
            let flow = Flow::of(json!([
                {"kind": "SetValue", "path": "Local.tenant_secret", "value": "=System.LastMessageText"},
                {"kind": "Question", "question": {"text": "Continue?"}, "variable": "Local.answer"},
                {"kind": "SendActivity", "activity": {"text": "=Local.tenant_secret"}},
            ]));
            let first = flow.run(Message::user("first-secret")).await;
            let question = first.questions()[0].request_id.clone();
            let conversation = first.get("System.ConversationId").clone();
            let saved = flow
                .storage
                .latest(flow.workflow.name())
                .await
                .unwrap()
                .unwrap();
            assert!(saved.pending_request_info_events.contains_key(&question));
            flow.answer(&question, say("finish first")).await;

            let second = flow.run(Message::user("second-secret")).await;
            let other = second.questions()[0].request_id.clone();
            flow.answer(&other, say("finish second")).await;

            let storage = || Arc::<InMemoryCheckpointStorage>::clone(&flow.storage);
            let restore = flow.workflow.resume().storage(storage());
            let restore = restore.checkpoint(&saved.checkpoint_id);
            let result = if restore_with_responses {
                in_time(
                    restore
                        .answer(&question, say("restored answer"))
                        .into_future(),
                )
                .await
            } else {
                in_time(restore.into_future()).await.unwrap();
                let run = flow
                    .workflow
                    .resume()
                    .answer(&question, say("restored answer"));
                in_time(run.storage(storage()).into_future()).await
            };
            assert_eq!(result.unwrap().outputs::<String>(), ["first-secret"]);
            let last = flow
                .storage
                .latest(flow.workflow.name())
                .await
                .unwrap()
                .unwrap();
            let state = &last.state[STATE];
            let local = json!({"tenant_secret": "first-secret", "answer": "restored answer"});
            assert_eq!(state["Local"], local);
            assert_eq!(state["Inputs"], json!({"input": "first-secret"}));
            assert_eq!(state["System"]["ConversationId"], conversation);
        }
    }

    #[tokio::test]
    async fn test_devui_declarative_workflow_categorizes_message_input() {
        let yaml = include_str!("../../samples/workflows/age.yaml");
        let flow = Flow::from(WorkflowFactory::new().workflow_from_yaml(yaml).unwrap());
        for (age, category) in [
            (8, "child"),
            (16, "teenager"),
            (25, "adult"),
            (70, "senior"),
        ] {
            let ran = flow.run(Message::user(age.to_string())).await;
            let expected = format!("categorized as: {category}");
            assert!(
                ran.outputs().iter().any(|text| text.contains(&expected)),
                "{age}"
            );
        }
    }
}

mod test_workflow_factory_set_value_alias {
    use serde_json::json;

    use crate::support::flow::run;

    #[tokio::test]
    async fn test_set_value_variable_alias_persists_in_checkpoint() {
        for variable in [json!("Local.target"), json!({"path": "Local.target"})] {
            let set = json!({"kind": "SetValue", "variable": variable, "value": "from variable"});
            assert_eq!(run(json!([set])).await.get("Local.target"), "from variable");
        }
    }
}
