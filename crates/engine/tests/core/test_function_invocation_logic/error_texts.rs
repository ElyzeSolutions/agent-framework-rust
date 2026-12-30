//! What the model, the log and the saved form say about an error of a tool.

use agent_framework_core::types::{ChatResponse, Content, JsonMap};
use agent_framework_core::{Json, Tool};
use agent_framework_testkit::{
    FakeClient, Logs, Play, answer, contents, failing_tool, options, say, update,
};
use serde_json::json;

use super::{PRIVATE, call, empty_call};

/// The model calls the tool, and then it says something.
fn client(call: Content, is_streamed: bool) -> FakeClient {
    if is_streamed {
        FakeClient::new([
            vec![update(vec![call])],
            vec![update(vec![Content::text("done")])],
        ])
    } else {
        FakeClient::new([answer(vec![call]), say("done")])
    }
}

/// The text for the model and the real text of the one error.
fn error_of(response: &ChatResponse) -> (String, String) {
    let contents = contents(&response.messages).into_iter();
    let results: Vec<_> = contents.filter_map(Content::as_function_result).collect();
    assert_eq!(results.len(), 1);
    (
        results[0].text().to_owned(),
        results[0].exception.clone().unwrap(),
    )
}

async fn run(tool: &Tool, call: Content, is_streamed: bool, shows: bool) -> ChatResponse {
    let client = client(call, is_streamed);
    let play = Play::new(&client, options(std::slice::from_ref(tool)));
    let play = play.config(|config| config.shows_errors_to_model = shows);
    let played = play.run(is_streamed).await;
    assert_eq!(client.calls(), 2);
    if is_streamed {
        let shown = json!(played.updates).to_string();
        assert_eq!(
            shown.contains(PRIVATE),
            shows && tool.name() != "typed_function"
        );
    }
    let response = played.response().clone();
    assert_eq!(response.messages.last().unwrap().text(), "done");
    response
}

/// A value that has no JSON form.
struct Unsupported;

impl serde::Serialize for Unsupported {
    fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        let text = format!("Unsupported result: {PRIVATE}");
        Err(serde::ser::Error::custom(text))
    }
}

const WARNING: &str = "raised an exception; returning an error result to the model.";
const ADVICE: &str = "Set `shows_errors_to_model`";

#[tokio::test]
async fn test_function_invocation_result_parser_failure() {
    for is_streamed in [false, true] {
        for shows in [false, true] {
            for logs_private_data in [false, true] {
                let schema = json!({"type": "object", "properties": {}});
                let tool = Tool::with_schema("make_result", "", schema, |_: JsonMap, _| {
                    std::future::ready(Json(Unsupported))
                });
                let logs = Logs::start();
                let client = client(empty_call("1", "make_result"), is_streamed);
                let play = Play::new(&client, options(std::slice::from_ref(&tool)));
                let play = play.config(|config| {
                    config.shows_errors_to_model = shows;
                    config.logs_private_data = logs_private_data;
                });
                let played = play.run(is_streamed).await;
                let response = played.response();
                let (text, real) = error_of(response);
                let detail = format!("Unsupported result: {PRIVATE}");
                assert_eq!(real, detail);
                let expected = if shows {
                    format!("Error: Function failed. Exception: {detail}")
                } else {
                    "Error: Function failed.".to_owned()
                };
                assert_eq!(text, expected);
                assert_eq!(json!(response).to_string().contains(PRIVATE), shows);
                assert_eq!(response.messages.last().unwrap().text(), "done");
                let requests = client.requests();
                assert_eq!(requests.len(), 2);
                let sent = requests[1].messages.visible();
                assert_eq!(
                    agent_framework_testkit::results(sent),
                    [("1", expected.as_str())]
                );
                assert_eq!(tool.call_count(), 1);
                let warnings = logs.warnings();
                assert_eq!(warnings.len(), 1, "{warnings:?}");
                assert!(warnings[0].contains(WARNING));
                assert_eq!(warnings[0].contains(PRIVATE), logs_private_data);
                assert_eq!(warnings[0].contains(ADVICE), !shows);
            }
        }
    }
}

#[tokio::test]
async fn test_function_execution_error_warning_recommends_detailed_errors_only_when_disabled() {
    for shows in [false, true] {
        for logs_private_data in [false, true] {
            let tool = failing_tool("error_function", &format!("Tool failure: {PRIVATE}"));
            let logs = Logs::start();
            let client = client(empty_call("1", "error_function"), false);
            let play = Play::new(&client, options(&[tool])).config(|config| {
                config.shows_errors_to_model = shows;
                config.logs_private_data = logs_private_data;
            });
            let response = play.whole().await.unwrap().response;
            assert_eq!(error_of(&response).0.contains(PRIVATE), shows);
            let warnings = logs.warnings();
            assert_eq!(warnings.len(), 1, "{warnings:?}");
            assert!(warnings[0].starts_with(&format!("Function 'error_function' {WARNING}")));
            assert_eq!(warnings[0].contains(ADVICE), !shows);
            assert_eq!(warnings[0].contains(PRIVATE), logs_private_data);
        }
    }
}

/// A tool that fails with a private text.
async fn failure(is_streamed: bool, shows: bool) -> ChatResponse {
    let tool = failing_tool(
        "error_function",
        &format!("Specific error message: {PRIVATE}"),
    );
    run(&tool, empty_call("1", "error_function"), is_streamed, shows).await
}

fn assert_hidden(response: &ChatResponse) {
    let (text, real) = error_of(response);
    assert!(text.contains("Error:") && !text.contains("Specific error message"));
    assert!(real.contains(PRIVATE));
    assert!(!json!(response).to_string().contains(PRIVATE));
}

fn assert_shown(response: &ChatResponse) {
    let (text, _) = error_of(response);
    assert!(text.contains("Exception: Specific error message"));
    assert!(json!(response).to_string().contains(PRIVATE));
}

#[tokio::test]
async fn test_function_invocation_config_include_detailed_errors_false() {
    assert_hidden(&failure(false, false).await);
}

#[tokio::test]
async fn test_function_invocation_config_include_detailed_errors_true() {
    assert_shown(&failure(false, true).await);
}

#[tokio::test]
async fn test_streaming_function_invocation_config_include_detailed_errors_true() {
    assert_shown(&failure(true, true).await);
}

#[tokio::test]
async fn test_streaming_function_invocation_config_include_detailed_errors_false() {
    assert_hidden(&failure(true, false).await);
}

/// A call with an argument of the wrong type. The tool does not run.
async fn wrong_argument(is_streamed: bool, shows: bool) -> String {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Arguments {
        arg1: i64,
    }
    let tool = Tool::new("typed_function", "", async |arguments: Arguments| {
        format!("Got {}", arguments.arg1)
    });
    let call = call("1", "typed_function", "not_an_int");
    let (text, real) = error_of(&run(&tool, call, is_streamed, shows).await);
    assert_ne!(real, "");
    assert!(text.contains("Argument parsing failed"), "{text}");
    text
}

#[tokio::test]
async fn test_argument_validation_error_with_detailed_errors() {
    assert!(wrong_argument(false, true).await.contains("Exception:"));
}

#[tokio::test]
async fn test_argument_validation_error_without_detailed_errors() {
    assert!(!wrong_argument(false, false).await.contains("Exception:"));
}

#[tokio::test]
async fn test_streaming_argument_validation_error_with_detailed_errors() {
    assert!(wrong_argument(true, true).await.contains("Exception:"));
}

#[tokio::test]
async fn test_streaming_argument_validation_error_without_detailed_errors() {
    assert!(!wrong_argument(true, false).await.contains("Exception:"));
}
