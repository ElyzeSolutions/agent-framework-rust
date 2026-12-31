//! What the service sees of a command that this program ran.

use agent_framework_core::types::{Content, ContentKind, Message, ShellOutput, ToolOutput};
use serde_json::{Value, json};

use crate::requests::stateless;

const KIND: &str = "openai.responses.shell.output_type";

/// The output for the old and for the new shell tool of the service.
fn both(result: &Content) -> (Value, Value) {
    let local = result
        .clone()
        .with_property(KIND, "local_shell_call_output")
        .with_property("openai.responses.local_shell.call_item_id", "lsh_1");
    let new = result.clone().with_property(KIND, "shell_call_output");
    let items = stateless(&[Message::tool(vec![local, new])]);
    let [local, new] = <[Value; 2]>::try_from(items).unwrap();
    let local = serde_json::from_str(local["output"].as_str().unwrap()).unwrap();
    (local, new["output"].clone())
}

fn failed(text: &str, reason: &str) -> Content {
    let mut content = Content::function_result("call-1", text);
    content.as_function_result_mut().unwrap().exception = Some(reason.into());
    content
}

#[test]
fn test_shell_output_payloads_do_not_expose_exception_diagnostics() {
    let reason = "test-token-value at /srv/private/tool.py";
    let text = "Error: Function failed.";
    let (local, new) = both(&failed(text, reason));
    assert_eq!(local["stdout"], text);
    assert_eq!(local["exit_code"], 1);
    let outcome = json!({"type": "exit", "exit_code": 1});
    assert_eq!(
        new,
        json!([{"stdout": text, "stderr": "", "outcome": outcome}])
    );
    assert!(!format!("{local}{new}").contains(reason));

    let (local, new) = both(&failed("failed", ""));
    assert_eq!(local["exit_code"], 1);
    assert_eq!(new[0]["outcome"], outcome);
}

#[test]
fn test_shell_output_payloads_use_structured_function_result_items() {
    let exit = |code: i64| json!({"type": "exit", "exit_code": code});
    for (stdout, stderr, code, is_cut, timed_out, expected, outcome) in [
        ("ok", "", 0, false, false, "ok", exit(0)),
        ("", "command failed", 3, false, false, "", exit(3)),
        (
            "partial",
            "timeout details",
            124,
            false,
            true,
            "partial",
            json!({"type": "timeout"}),
        ),
        (
            "partial output",
            "",
            0,
            true,
            false,
            "partial output\n[output truncated]",
            exit(0),
        ),
        (
            "",
            "partial error",
            1,
            true,
            false,
            "[output truncated]",
            exit(1),
        ),
    ] {
        let text = Content::text("model-facing shell result")
            .with_property("stdout", stdout)
            .with_property("stderr", stderr)
            .with_property("exit_code", code)
            .with_property("truncated", is_cut)
            .with_property("timed_out", timed_out);
        let result = Content::function_result("call-structured", text.clone());
        let read = Content::from_json(result.to_json()).unwrap();
        let ContentKind::FunctionResult(body) = &read.kind else {
            panic!("{read:?}")
        };
        assert_eq!(body.text(), "model-facing shell result");
        let items = body.items.as_ref().unwrap();
        assert_eq!(items[0].additional_properties, text.additional_properties);
        let (local, new) = both(&read);
        assert_eq!(
            local,
            json!({"stdout": expected, "stderr": stderr, "exit_code": code, "timed_out": timed_out})
        );
        assert_eq!(
            new,
            json!([{"stdout": expected, "stderr": stderr, "outcome": outcome}])
        );
    }
}

#[test]
fn test_shell_output_payloads_accept_native_shell_command_output() {
    let output = ShellOutput {
        stdout: Some("native output".into()),
        stderr: Some("native error".into()),
        exit_code: Some(9),
        timed_out: Some(false),
    };
    let output = ToolOutput::from(vec![Content::from(output)]);
    let (local, new) = both(&Content::function_result("call-native", output));
    assert_eq!(
        local,
        json!({"stdout": "native output", "stderr": "native error", "timed_out": false, "exit_code": 9})
    );
    let outcome = json!({"type": "exit", "exit_code": 9});
    assert_eq!(
        new,
        json!([{"stdout": "native output", "stderr": "native error", "outcome": outcome}])
    );
}
