//! A parser between the value of a tool and the model.

use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use agent_framework_core::telemetry::metrics::TOOL_DURATION;
use agent_framework_core::telemetry::names;
use agent_framework_core::types::{Content, ErrorKind, JsonMap};
use agent_framework_core::{IntoToolOutput, Json, Tool, ToolContext, ToolError, Values};
use agent_framework_testkit::{Recorder, Recording, SpanRecord};
use serde::Serialize;
use serde::ser::{Error as _, Serializer};
use serde_json::{Value, json};

use super::{Nothing, call};

fn make_result() -> Tool {
    Tool::new("make_result", "", async |_: Nothing| {
        Json(json!({"value": "unparsed-value"}))
    })
}

#[derive(Debug)]
struct Unsupported;

impl std::fmt::Display for Unsupported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Unsupported result")
    }
}

impl std::error::Error for Unsupported {}

#[tokio::test]
async fn test_invoke_result_parser_exception_propagates() {
    for (is_on, is_sensitive) in [(false, false), (true, false), (true, true)] {
        let recording = Recorder::start();
        let switches = [
            ("ENABLE_INSTRUMENTATION", &*is_on.to_string()),
            ("ENABLE_SENSITIVE_DATA", &*is_sensitive.to_string()),
        ];
        let telemetry = recording.telemetry(&switches).unwrap();
        let context = || ToolContext {
            values: Values::new().with(telemetry.clone()),
            ..ToolContext::default()
        };
        let seen = Arc::new(Mutex::new(Vec::new()));
        let store = Arc::clone(&seen);
        let parse = move |value: Value| {
            store.lock().unwrap().push(value);
            Err::<String, _>(Unsupported)
        };
        let tool = make_result()
            .with_result_parser(parse)
            .max_failures(NonZeroU32::MIN);

        let call = tool.invoke(JsonMap::new(), context());
        let Err(ToolError::Failed(error)) = call.await else {
            panic!("the parser did not fail");
        };
        assert_eq!(error.kind(), ErrorKind::Other);
        assert!(error.downcast_ref::<Unsupported>().is_some());
        assert!(!format!("{error:?}").contains("unparsed-value"));
        assert_eq!((tool.call_count(), tool.failure_count()), (1, 1));

        let call = tool.invoke(JsonMap::new(), context());
        let Err(ToolError::Refused(text)) = call.await else {
            panic!("the tool ran again");
        };
        assert!(text.contains("maximum exception limit"));
        assert_eq!((tool.call_count(), tool.failure_count()), (1, 1));
        assert_eq!(*seen.lock().unwrap(), [json!({"value": "unparsed-value"})]);
        check_telemetry(&recording, is_on, is_sensitive);
    }
}

/// The first call failed in the parser, and the second one at the limit. The value of the tool is nowhere.
fn check_telemetry(recording: &Recording, is_on: bool, is_sensitive: bool) {
    let everything = recording.everything();
    assert!(!everything.contains("unparsed-value"));
    assert!(!everything.contains("succeeded"));
    assert_eq!(everything.contains("Unsupported result"), is_sensitive);
    let kinds: Vec<_> = if is_on {
        vec![Some("Other"), Some("Tool")]
    } else {
        Vec::new()
    };
    let spans = recording.spans();
    let told = spans.iter().map(|span| span.get(names::ERROR_TYPE));
    let told: Vec<_> = told.collect();
    let told: Vec<_> = told.iter().map(Option::as_deref).collect();
    assert_eq!(told, kinds);
    assert!(spans.iter().all(SpanRecord::is_error));
    let results = spans.iter().filter_map(|span| span.get(names::TOOL_RESULT));
    assert_eq!(results.count(), 0);
    let measured = recording.measured(&TOOL_DURATION);
    let told: Vec<_> = measured
        .iter()
        .map(|one| one.get(names::ERROR_TYPE))
        .collect();
    assert_eq!(told, kinds);
}

#[tokio::test]
async fn test_invoke_result_parser_success() {
    async fn check<O: IntoToolOutput + 'static>(parsed: fn() -> O) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let store = Arc::clone(&seen);
        let tool = make_result().with_result_parser(move |value| {
            store.lock().unwrap().push(value);
            parsed()
        });
        let result = tool.invoke(JsonMap::new(), ToolContext::default());
        assert_eq!(result.await.unwrap(), [Content::text("parsed-value")]);
        assert_eq!(*seen.lock().unwrap(), [json!({"value": "unparsed-value"})]);
    }
    check(|| "parsed-value").await;
    check(|| vec![Content::text("parsed-value")]).await;
}

/// The normal way to text can fail only when a value has no JSON form. The call still has a result, and it names only the type: the
/// value can hold data that the model must not see.
#[tokio::test]
async fn test_invoke_default_result_parser_failure_keeps_fallback() {
    struct Broken;
    impl Serialize for Broken {
        fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(S::Error::custom("Cannot convert result"))
        }
    }
    let tool = Tool::new("make_result", "", async |_: Nothing| Json(vec![Broken]));
    let text = call(&tool, json!({})).await.unwrap();
    assert_eq!(text, "[Vec<Broken> could not be serialized as JSON]");
    assert_eq!(tool.failure_count(), 0);
}
