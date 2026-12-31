use agent_framework_ag_ui::{EventWriter, Prediction};

use super::support::*;

/// `PredictiveStateHandler`
fn handler(config: &Value) -> Prediction {
    Prediction::new(rules_of(config))
}

/// `extract_state_value`: the first field that these arguments set.
fn value_of(handler: &Prediction, tool: &str, arguments: &Value) -> Value {
    let arguments = agent_framework_ag_ui::read_object(arguments).unwrap_or_default();
    let values = handler.values_of(tool, &arguments);
    values
        .into_iter()
        .next()
        .map_or(Value::Null, |(key, value)| json!([key, value]))
}

/// `emit_streaming_deltas`
fn deltas(handler: &mut Prediction, call: usize, tool: &str, piece: &str) -> Value {
    as_json(handler.read(call, tool, piece))
}

fn pending(handler: &mut Prediction) -> Value {
    handler.take_pending().into()
}

mod test_extract_state_value {
    use super::*;

    #[test]
    fn test_no_config() {
        let handler = handler(&json!({}));
        let result = value_of(&handler, "some_tool", &json!({"arg": "value"}));
        assert!(result.is_null());
    }

    #[test]
    fn test_no_args() {
        let handler = handler(&json!({"key": {"tool": "tool", "tool_argument": "arg"}}));
        let result = value_of(&handler, "tool", &Value::Null);
        assert!(result.is_null());
    }

    #[test]
    fn test_empty_args() {
        let handler = handler(&json!({"key": {"tool": "tool", "tool_argument": "arg"}}));
        let result = value_of(&handler, "tool", &json!(""));
        assert!(result.is_null());
    }

    #[test]
    fn test_tool_not_in_config() {
        let handler = handler(&json!({"key": {"tool": "other_tool", "tool_argument": "arg"}}));
        let result = value_of(&handler, "some_tool", &json!({"arg": "value"}));
        assert!(result.is_null());
    }

    #[test]
    fn test_extracts_specific_argument() {
        let handler =
            handler(&json!({"document": {"tool": "write_doc", "tool_argument": "content"}}));
        let result = value_of(&handler, "write_doc", &json!({"content": "Hello world"}));
        assert_eq!(result, json!(["document", "Hello world"]));
    }

    #[test]
    fn test_extracts_with_wildcard() {
        let handler = handler(&json!({"data": {"tool": "update_data", "tool_argument": "*"}}));
        let args = json!({"key1": "value1", "key2": "value2"});
        let result = value_of(&handler, "update_data", &args);
        assert_eq!(result, json!(["data", args]));
    }

    #[test]
    fn test_extracts_from_json_string() {
        let handler =
            handler(&json!({"document": {"tool": "write_doc", "tool_argument": "content"}}));
        let result = value_of(
            &handler,
            "write_doc",
            &json!("{\"content\": \"Hello world\"}"),
        );
        assert_eq!(result, json!(["document", "Hello world"]));
    }

    #[test]
    fn test_argument_not_in_args() {
        let handler =
            handler(&json!({"document": {"tool": "write_doc", "tool_argument": "content"}}));
        let result = value_of(&handler, "write_doc", &json!({"other": "value"}));
        assert!(result.is_null());
    }
}

mod test_is_predictive_tool {
    use super::*;

    #[test]
    fn test_none_tool_name() {
        let handler = handler(&json!({"key": {"tool": "some_tool", "tool_argument": "arg"}}));
        assert!(!handler.has_tool(""));
    }

    #[test]
    fn test_no_config() {
        let handler = handler(&json!({}));
        assert!(!handler.has_tool("some_tool"));
    }

    #[test]
    fn test_tool_in_config() {
        let handler = handler(&json!({"key": {"tool": "some_tool", "tool_argument": "arg"}}));
        assert!(handler.has_tool("some_tool"));
    }

    #[test]
    fn test_tool_not_in_config() {
        let handler = handler(&json!({"key": {"tool": "other_tool", "tool_argument": "arg"}}));
        assert!(!handler.has_tool("some_tool"));
    }
}

mod test_emit_streaming_deltas {
    use super::*;

    #[test]
    fn test_no_tool_name() {
        let mut handler = handler(&json!({"key": {"tool": "tool", "tool_argument": "arg"}}));
        let result = deltas(&mut handler, 0, "", "{\"arg\": \"value\"}");
        assert_eq!(result, json!([]));
    }

    #[test]
    fn test_no_config() {
        let mut handler = handler(&json!({}));
        let result = deltas(&mut handler, 0, "some_tool", "{\"arg\": \"value\"}");
        assert_eq!(result, json!([]));
    }

    #[test]
    fn test_accumulates_args() {
        let mut handler = handler(&json!({"doc": {"tool": "write", "tool_argument": "text"}}));
        deltas(&mut handler, 0, "write", "{\"text");
        deltas(&mut handler, 0, "write", "\": \"hello");
        assert_eq!(pending(&mut handler), json!({"doc": "hello"}));
    }

    #[test]
    fn test_emits_delta_on_complete_json() {
        let mut handler = handler(&json!({"doc": {"tool": "write", "tool_argument": "text"}}));
        let events = deltas(&mut handler, 0, "write", "{\"text\": \"hello\"}");
        assert_eq!(len(&events), 1);
        assert_eq!(events[0]["type"], "STATE_DELTA");
        assert_eq!(events[0]["delta"][0]["path"], "/doc");
        assert_eq!(events[0]["delta"][0]["value"], "hello");
        assert_eq!(events[0]["delta"][0]["op"], "replace");
    }

    #[test]
    fn test_emits_delta_on_partial_json() {
        let mut handler = handler(&json!({"doc": {"tool": "write", "tool_argument": "text"}}));
        let events = deltas(&mut handler, 0, "write", "{\"text\": \"hel");
        assert_eq!(len(&events), 1);
        assert_eq!(events[0]["delta"][0]["value"], "hel");
    }

    #[test]
    fn test_does_not_emit_duplicate_deltas() {
        let mut handler = handler(&json!({"doc": {"tool": "write", "tool_argument": "text"}}));
        let events1 = deltas(&mut handler, 0, "write", "{\"text\": \"hello\"}");
        assert_eq!(len(&events1), 1);
        let events2 = deltas(&mut handler, 1, "write", "{\"text\": \"hello\"}");
        assert_eq!(len(&events2), 0);
    }

    #[test]
    fn test_emits_delta_on_value_change() {
        let mut handler = handler(&json!({"doc": {"tool": "write", "tool_argument": "text"}}));
        let events1 = deltas(&mut handler, 0, "write", "{\"text\": \"hello\"}");
        assert_eq!(len(&events1), 1);
        let events2 = deltas(&mut handler, 1, "write", "{\"text\": \"world\"}");
        assert_eq!(len(&events2), 1);
        assert_eq!(events2[0]["delta"][0]["value"], "world");
    }

    #[test]
    fn test_tracks_pending_updates() {
        let mut handler = handler(&json!({"doc": {"tool": "write", "tool_argument": "text"}}));
        deltas(&mut handler, 0, "write", "{\"text\": \"hello\"}");
        assert_eq!(pending(&mut handler), json!({"doc": "hello"}));
    }
}

mod test_emit_partial_deltas {
    use super::*;

    #[test]
    fn test_unescapes_newlines() {
        let mut handler = handler(&json!({"doc": {"tool": "write", "tool_argument": "text"}}));
        let events = deltas(&mut handler, 0, "write", "{\"text\": \"line1\\nline2");
        assert_eq!(len(&events), 1);
        assert_eq!(events[0]["delta"][0]["value"], "line1\nline2");
    }

    #[test]
    fn test_handles_escaped_quotes_partially() {
        let mut handler = handler(&json!({"doc": {"tool": "write", "tool_argument": "text"}}));
        let events = deltas(&mut handler, 0, "write", "{\"text\": \"say \\\"hi");
        assert_eq!(len(&events), 1);
        assert_eq!(events[0]["delta"][0]["value"], "say \"hi");
    }

    #[test]
    fn test_unescapes_backslashes() {
        let mut handler = handler(&json!({"doc": {"tool": "write", "tool_argument": "text"}}));
        let events = deltas(&mut handler, 0, "write", "{\"text\": \"path\\\\to\\\\file");
        assert_eq!(len(&events), 1);
        assert_eq!(events[0]["delta"][0]["value"], "path\\to\\file");
    }
}

mod test_emit_complete_deltas {
    use super::*;

    #[test]
    fn test_emits_for_matching_tool() {
        let mut handler = handler(&json!({"doc": {"tool": "write", "tool_argument": "text"}}));
        let events = deltas(
            &mut handler,
            0,
            "write",
            &dumps(&json!({"text": "content"})),
        );
        assert_eq!(len(&events), 1);
        assert_eq!(events[0]["delta"][0]["value"], "content");
    }

    #[test]
    fn test_skips_non_matching_tool() {
        let mut handler = handler(&json!({"doc": {"tool": "write", "tool_argument": "text"}}));
        let events = deltas(
            &mut handler,
            0,
            "other_tool",
            &dumps(&json!({"text": "content"})),
        );
        assert_eq!(len(&events), 0);
    }

    #[test]
    fn test_handles_wildcard_argument() {
        let mut handler = handler(&json!({"data": {"tool": "update", "tool_argument": "*"}}));
        let args = json!({"key1": "val1", "key2": "val2"});
        let events = deltas(&mut handler, 0, "update", &dumps(&args));
        assert_eq!(len(&events), 1);
        assert_eq!(events[0]["delta"][0]["value"], args);
    }

    #[test]
    fn test_skips_missing_argument() {
        let mut handler = handler(&json!({"doc": {"tool": "write", "tool_argument": "text"}}));
        let events = deltas(&mut handler, 0, "write", &dumps(&json!({"other": "value"})));
        assert_eq!(len(&events), 0);
    }
}

mod test_create_delta_event {
    use super::*;

    #[test]
    fn test_creates_event() {
        let mut handler = handler(&json!({"key": {"tool": "tool", "tool_argument": "arg"}}));
        let events = deltas(&mut handler, 0, "tool", r#"{"arg": "value"}"#);
        assert_eq!(events[0]["type"], "STATE_DELTA");
        assert_eq!(events[0]["delta"][0]["op"], "replace");
        assert_eq!(events[0]["delta"][0]["path"], "/key");
        assert_eq!(events[0]["delta"][0]["value"], "value");
    }
}

mod test_apply_pending_updates {
    use super::*;

    #[test]
    fn test_applies_pending_to_current() {
        let rules = json!({
            "doc": {"tool": "write", "tool_argument": "text"},
            "count": {"tool": "write", "tool_argument": "count"},
        });
        let state = json!({"existing": "value"});
        let mut writer = EventWriter::new()
            .state_at_start(object(&state))
            .predict(rules_of(&rules));
        let call = json!({"type": "function_call", "call_id": "c", "name": "write", "arguments": {"text": "new content", "count": 5}});
        writer.write(&content(&call));
        assert_eq!(json!(writer.state()), state);
        writer.write(&content(&function_result("c", "done")));
        assert_eq!(
            json!(writer.state()),
            json!({"existing": "value", "doc": "new content", "count": 5})
        );
    }

    #[test]
    fn test_clears_pending_updates() {
        let mut handler = handler(&json!({"doc": {"tool": "write", "tool_argument": "text"}}));
        deltas(&mut handler, 0, "write", r#"{"text": "hello"}"#);
        assert_eq!(pending(&mut handler), json!({"doc": "hello"}));
        assert_eq!(pending(&mut handler), json!({}));
    }

    #[test]
    fn test_overwrites_existing_keys() {
        let rules = json!({"doc": {"tool": "write", "tool_argument": "text"}});
        let mut writer = EventWriter::new()
            .state_at_start(object(&json!({"doc": "old"})))
            .predict(rules_of(&rules));
        let call = json!({"type": "function_call", "call_id": "c", "name": "write", "arguments": {"text": "new"}});
        writer.write(&content(&call));
        writer.write(&content(&function_result("c", "done")));
        assert_eq!(json!(writer.state()), json!({"doc": "new"}));
    }
}
