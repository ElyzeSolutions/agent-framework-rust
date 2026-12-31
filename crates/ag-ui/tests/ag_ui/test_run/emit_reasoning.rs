use super::super::support::*;

mod test_reasoning_in_snapshot {
    use super::*;

    #[test]
    fn test_reasoning_persisted_to_flow_state() {
        let mut flow = Flow::new();
        let content = json!({
            "type": "text_reasoning",
            "id": "reason_persist",
            "text": "Let me think step by step.",
        });
        flow.emit(&content);
        assert_eq!(len(&flow.reasoning()), 1);
        assert_eq!(flow.reasoning()[0]["id"], "reason_persist");
        assert_eq!(flow.reasoning()[0]["role"], "reasoning");
        assert_eq!(flow.reasoning()[0]["content"], "Let me think step by step.");
        assert!(!has(&flow.reasoning()[0], "encryptedValue"));
    }

    #[test]
    fn test_reasoning_with_encrypted_value_persisted() {
        let mut flow = Flow::new();
        let content = json!({
            "type": "text_reasoning",
            "id": "reason_enc",
            "text": "visible reasoning",
            "protected_data": "encrypted-data-123",
        });
        flow.emit(&content);
        assert_eq!(len(&flow.reasoning()), 1);
        assert_eq!(flow.reasoning()[0]["encryptedValue"], "encrypted-data-123");
    }

    #[test]
    fn test_snapshot_includes_reasoning() {
        let mut flow = Flow::new();
        flow.emit(&json!({"type": "text_reasoning", "id": "r1", "text": "Thinking..."}));
        flow.emit(&json!({"type": "text", "text": "Here is my answer."}));
        let snapshot = flow.snapshot(&json!([]));
        let roles = each(&snapshot["messages"], "role");
        assert!(has(&roles, "reasoning"));
    }

    #[test]
    fn test_snapshot_preserves_reasoning_encrypted_value() {
        let mut flow = Flow::new();
        let content = json!({
            "type": "text_reasoning",
            "id": "reason_e2e",
            "text": "visible",
            "protected_data": "secret-data",
        });
        flow.emit(&content);
        let text_content = json!({"type": "text", "text": "Final answer."});
        flow.emit(&text_content);
        let snapshot = flow.snapshot(&json!([]));
        let reasoning_msgs = items(&snapshot["messages"])
            .filter(|m| m["role"] == "reasoning")
            .cloned()
            .collect::<Value>();
        assert_eq!(len(&reasoning_msgs), 1);
        let msg = &reasoning_msgs[0];
        assert_eq!(msg["content"], "visible");
        assert_eq!(msg["encryptedValue"], "secret-data");
    }

    #[test]
    fn test_emit_content_routes_reasoning_with_flow() {
        let mut flow = Flow::new();
        let content = json!({"type": "text_reasoning", "text": "routed reasoning"});
        flow.emit(&content);
        assert_eq!(len(&flow.reasoning()), 1);
        assert_eq!(flow.reasoning()[0]["content"], "routed reasoning");
    }

    #[test]
    fn test_reasoning_without_flow_does_not_error() {
        let content = json!({"type": "text_reasoning", "text": "no flow"});
        let events = whole(&content);
        assert_eq!(len(&events), 5);
        assert_eq!(events[0]["type"], "REASONING_START");
    }

    #[test]
    fn test_snapshot_reasoning_ordering() {
        let mut flow = Flow::new();
        let reasoning_content =
            json!({"type": "text_reasoning", "id": "r1", "text": "Thinking..."});
        flow.emit(&reasoning_content);
        let text_content = json!({"type": "text", "text": "Answer"});
        flow.emit(&text_content);
        let snapshot = flow.snapshot(&json!([{"id": "u1", "role": "user", "content": "Hi"}]));
        assert_eq!(len(&snapshot["messages"]), 3);
        let roles = each(&snapshot["messages"], "role");
        assert_eq!(roles, json!(["user", "reasoning", "assistant"]));
    }

    #[test]
    fn test_reasoning_accumulates_incremental_deltas() {
        let mut flow = Flow::new();
        let content1 = json!({"type": "text_reasoning", "id": "reason_inc", "text": "First "});
        let content2 = json!({"type": "text_reasoning", "id": "reason_inc", "text": "second "});
        let content3 = json!({"type": "text_reasoning", "id": "reason_inc", "text": "third."});
        flow.emit(&content1);
        flow.emit(&content2);
        flow.emit(&content3);
        assert_eq!(len(&flow.reasoning()), 1);
        assert_eq!(flow.reasoning()[0]["id"], "reason_inc");
        assert_eq!(flow.reasoning()[0]["content"], "First second third.");
    }

    #[test]
    fn test_reasoning_accumulates_distinct_message_ids() {
        let mut flow = Flow::new();
        let content_a = json!({"type": "text_reasoning", "id": "a", "text": "alpha"});
        let content_b = json!({"type": "text_reasoning", "id": "b", "text": "beta"});
        flow.emit(&content_a);
        flow.emit(&content_b);
        assert_eq!(len(&flow.reasoning()), 2);
        assert_eq!(flow.reasoning()[0]["content"], "alpha");
        assert_eq!(flow.reasoning()[1]["content"], "beta");
    }

    #[test]
    fn test_reasoning_encrypted_value_updated_on_later_delta() {
        let mut flow = Flow::new();
        let content1 = json!({"type": "text_reasoning", "id": "enc_late", "text": "part1 "});
        let content2 = json!({
            "type": "text_reasoning",
            "id": "enc_late",
            "text": "part2",
            "protected_data": "encrypted-payload",
        });
        flow.emit(&content1);
        flow.emit(&content2);
        assert_eq!(len(&flow.reasoning()), 1);
        assert_eq!(flow.reasoning()[0]["content"], "part1 part2");
        assert_eq!(flow.reasoning()[0]["encryptedValue"], "encrypted-payload");
    }

    #[test]
    fn test_reasoning_done_after_deltas_does_not_duplicate() {
        let mut flow = Flow::new();
        let msg_id = "reason_dedup";
        let delta1 = json!({"type": "text_reasoning", "id": msg_id, "text": "Hello "});
        let delta2 = json!({"type": "text_reasoning", "id": msg_id, "text": "world"});
        flow.emit(&delta1);
        flow.emit(&delta2);
        assert_eq!(len(&flow.reasoning()), 1);
        assert_eq!(flow.reasoning()[0]["content"], "Hello world");
        assert_eq!(flow.reasoning()[0]["id"], msg_id);
    }

    #[test]
    fn test_reasoning_deltas_emit_one_content_event_each() {
        let mut flow = Flow::new();
        let msg_id = "reason_evt";
        let delta1 = json!({"type": "text_reasoning", "id": msg_id, "text": "Think "});
        let delta2 = json!({"type": "text_reasoning", "id": msg_id, "text": "hard"});
        let events1 = flow.emit(&delta1);
        let events2 = flow.emit(&delta2);
        let close_events = flow.finish();
        let all_events = chain(&[events1, events2, close_events]);
        let content_events = of_type(&all_events, "REASONING_MESSAGE_CONTENT");
        assert_eq!(len(&content_events), 2);
        assert_eq!(content_events[0]["delta"], "Think ");
        assert_eq!(content_events[1]["delta"], "hard");
        let start_events = of_type(&all_events, "REASONING_START");
        let end_events = of_type(&all_events, "REASONING_END");
        let msg_start_events = of_type(&all_events, "REASONING_MESSAGE_START");
        let msg_end_events = of_type(&all_events, "REASONING_MESSAGE_END");
        assert_eq!(len(&start_events), 1);
        assert_eq!(len(&end_events), 1);
        assert_eq!(len(&msg_start_events), 1);
        assert_eq!(len(&msg_end_events), 1);
    }

    #[test]
    fn test_reasoning_streaming_event_order() {
        let mut flow = Flow::new();
        let msg_id = "reason_order";
        let d1 = json!({"type": "text_reasoning", "id": msg_id, "text": "A "});
        let d2 = json!({"type": "text_reasoning", "id": msg_id, "text": "B "});
        let d3 = json!({"type": "text_reasoning", "id": msg_id, "text": "C"});
        let mut events = json!([]);
        extend(&mut events, &flow.emit(&d1));
        extend(&mut events, &flow.emit(&d2));
        extend(&mut events, &flow.emit(&d3));
        extend(&mut events, &flow.finish());
        assert_eq!(events[0]["type"], "REASONING_START");
        assert_eq!(events[1]["type"], "REASONING_MESSAGE_START");
        assert_eq!(events[2]["type"], "REASONING_MESSAGE_CONTENT");
        assert_eq!(events[2]["delta"], "A ");
        assert_eq!(events[3]["type"], "REASONING_MESSAGE_CONTENT");
        assert_eq!(events[3]["delta"], "B ");
        assert_eq!(events[4]["type"], "REASONING_MESSAGE_CONTENT");
        assert_eq!(events[4]["delta"], "C");
        assert_eq!(events[5]["type"], "REASONING_MESSAGE_END");
        assert_eq!(events[6]["type"], "REASONING_END");
        assert_eq!(len(&events), 7);
    }

    #[test]
    fn test_close_reasoning_block_noop_when_not_open() {
        let mut flow = Flow::new();
        assert_eq!(flow.finish(), json!([]));
    }

    #[test]
    fn test_close_reasoning_block_resets_state() {
        let mut flow = Flow::new();
        flow.emit(&json!({"type": "text_reasoning", "id": "r1", "text": "x"}));
        assert_eq!(each(&flow.finish(), "messageId"), json!(["r1", "r1"]));
        assert_eq!(flow.finish(), json!([]));
    }

    #[test]
    fn test_emit_content_closes_reasoning_on_text() {
        let mut flow = Flow::new();
        let reasoning = json!({"type": "text_reasoning", "id": "r1", "text": "thinking"});
        let text = json!({"type": "text", "text": "answer"});
        let r_events = flow.emit(&reasoning);
        let t_events = flow.emit(&text);
        assert_eq!(r_events[0]["type"], "REASONING_START");
        assert_eq!(t_events[0]["type"], "REASONING_MESSAGE_END");
        assert_eq!(t_events[1]["type"], "REASONING_END");
        assert_eq!(t_events[2]["type"], "TEXT_MESSAGE_START");
        assert_eq!(t_events[3]["type"], "TEXT_MESSAGE_CONTENT");
    }

    #[test]
    fn test_reasoning_distinct_ids_close_previous_block() {
        let mut flow = Flow::new();
        let c1 = json!({"type": "text_reasoning", "id": "block1", "text": "first"});
        let c2 = json!({"type": "text_reasoning", "id": "block2", "text": "second"});
        let events1 = flow.emit(&c1);
        let events2 = flow.emit(&c2);
        let close = flow.finish();
        assert_eq!(events1[0]["messageId"], "block1");
        assert_eq!(events2[0]["type"], "REASONING_MESSAGE_END");
        assert_eq!(events2[0]["messageId"], "block1");
        assert_eq!(events2[1]["type"], "REASONING_END");
        assert_eq!(events2[1]["messageId"], "block1");
        assert_eq!(events2[2]["type"], "REASONING_START");
        assert_eq!(events2[2]["messageId"], "block2");
        assert_eq!(close[0]["type"], "REASONING_MESSAGE_END");
        assert_eq!(close[0]["messageId"], "block2");
    }
}

mod test_emit_text_reasoning {
    use super::*;

    #[test]
    fn test_produces_reasoning_events() {
        let content = json!({
            "type": "text_reasoning",
            "id": "reason_1",
            "text": "The user is asking about weather, so I should call the weather tool.",
        });
        let events = whole(&content);
        assert_eq!(len(&events), 5);
        assert_eq!(events[0]["type"], "REASONING_START");
        assert_eq!(events[0]["messageId"], "reason_1");
        assert_eq!(events[1]["type"], "REASONING_MESSAGE_START");
        assert_eq!(events[1]["messageId"], "reason_1");
        assert_eq!(events[1]["role"], "reasoning");
        assert_eq!(events[2]["type"], "REASONING_MESSAGE_CONTENT");
        assert_eq!(events[2]["messageId"], "reason_1");
        assert_eq!(
            events[2]["delta"],
            "The user is asking about weather, so I should call the weather tool."
        );
        assert_eq!(events[3]["type"], "REASONING_MESSAGE_END");
        assert_eq!(events[3]["messageId"], "reason_1");
        assert_eq!(events[4]["type"], "REASONING_END");
        assert_eq!(events[4]["messageId"], "reason_1");
    }

    #[test]
    fn test_protected_data_emits_encrypted_value_event() {
        let content = json!({
            "type": "text_reasoning",
            "id": "reason_2",
            "text": "visible reasoning",
            "protected_data": "encrypted metadata",
        });
        let events = whole(&content);
        let encrypted_events = of_type(&events, "REASONING_ENCRYPTED_VALUE");
        assert_eq!(len(&encrypted_events), 1);
        assert_eq!(encrypted_events[0]["subtype"], "message");
        assert_eq!(encrypted_events[0]["entityId"], "reason_2");
        assert_eq!(encrypted_events[0]["encryptedValue"], "encrypted metadata");
    }

    #[test]
    fn test_protected_data_only_emits_event() {
        let content =
            json!({"type": "text_reasoning", "protected_data": "encrypted reasoning content"});
        let events = whole(&content);
        assert_eq!(len(&events), 5);
        assert_eq!(events[0]["type"], "REASONING_START");
        assert_eq!(events[1]["type"], "REASONING_MESSAGE_START");
        // In a stream more text can follow, so the value comes before the end.
        assert_eq!(events[3]["type"], "REASONING_MESSAGE_END");
        assert_eq!(events[2]["type"], "REASONING_ENCRYPTED_VALUE");
        assert_eq!(events[2]["encryptedValue"], "encrypted reasoning content");
        assert_eq!(events[4]["type"], "REASONING_END");
    }

    #[test]
    fn test_empty_text_and_no_protected_data_returns_empty() {
        let content = json!({"type": "text_reasoning"});
        let events = whole(&content);
        assert_eq!(events, json!([]));
    }

    #[test]
    fn test_generates_message_id_when_missing() {
        let content = json!({"type": "text_reasoning", "text": "thinking..."});
        let events = whole(&content);
        assert_eq!(len(&events), 5);
        assert!(!events[0]["messageId"].is_null());
        assert_ne!(events[0]["messageId"], "");
        assert_eq!(events[1]["messageId"], events[0]["messageId"]);
    }
}

mod test_reasoning_event_role {
    use super::*;

    #[test]
    fn test_reasoning_role_without_flow() {
        let content = json!({
            "type": "text_reasoning",
            "id": "reason_role_1",
            "text": "Thinking about the question.",
        });
        let events = whole(&content);
        let msg_starts = of_type(&events, "REASONING_MESSAGE_START");
        assert_eq!(len(&msg_starts), 1);
        assert_eq!(msg_starts[0]["role"], "reasoning");
    }

    #[test]
    fn test_reasoning_role_with_flow() {
        let mut flow = Flow::new();
        let content = json!({
            "type": "text_reasoning",
            "id": "reason_role_2",
            "text": "Reasoning in streaming mode.",
        });
        let events = flow.emit(&content);
        let msg_starts = of_type(&events, "REASONING_MESSAGE_START");
        assert_eq!(len(&msg_starts), 1);
        assert_eq!(msg_starts[0]["role"], "reasoning");
    }
}
