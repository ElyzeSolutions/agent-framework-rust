//! A parser between the value of a tool and the model.

use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, ErrorKind, JsonMap};
use agent_framework_core::{IntoToolOutput, Json, Tool, ToolContext, ToolError};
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
    let seen = Arc::new(Mutex::new(Vec::new()));
    let store = Arc::clone(&seen);
    let parse = move |value: Value| {
        store.lock().unwrap().push(value);
        Err::<String, _>(Unsupported)
    };
    let tool = make_result()
        .with_result_parser(parse)
        .max_failures(NonZeroU32::MIN);

    let Err(ToolError::Failed(error)) = call(&tool, json!({})).await else {
        panic!("the parser did not fail");
    };
    assert_eq!(error.kind(), ErrorKind::Other);
    assert!(error.downcast_ref::<Unsupported>().is_some());
    assert!(!format!("{error:?}").contains("unparsed-value"));
    assert_eq!((tool.call_count(), tool.failure_count()), (1, 1));

    let Err(ToolError::Refused(text)) = call(&tool, json!({})).await else {
        panic!("the tool ran again");
    };
    assert!(text.contains("maximum exception limit"));
    assert_eq!((tool.call_count(), tool.failure_count()), (1, 1));
    assert_eq!(*seen.lock().unwrap(), [json!({"value": "unparsed-value"})]);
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
