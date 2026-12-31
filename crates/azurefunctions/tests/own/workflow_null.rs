//! A `null` that a person or a program sends is a value. Only an empty body is none.

use agent_framework_azurefunctions::HttpRequest;
use agent_framework_workflows::DataType;
use serde_json::{Value, json};

use crate::stage::{Notes, asking, echoing, json_of, respond, stage, start};

const NAME: &str = "orders";

#[tokio::test]
async fn a_person_can_answer_with_null() {
    let notes = Notes::default();
    let kept = notes.clone();
    let host = stage(move || asking(NAME, &DataType::Any, &kept));
    host.run_root(NAME, &json!("which date?")).await;

    let empty = respond(NAME, "root", "approval", "");
    assert_eq!(host.respond(NAME, &empty).await.status, 400);
    assert_eq!(host.reply(NAME, "approval", &Value::Null).await, 200);

    assert_eq!(notes.all(), [Value::Null]);
    assert_eq!(host.outputs("root"), [Value::Null]);
    let shown = host.root(NAME).await;
    assert_eq!(shown["runtimeStatus"], "Completed");
    assert_eq!(shown["output"], json!([null]));
}

#[tokio::test]
async fn a_run_can_start_with_null() {
    let host = stage(echoing(NAME));
    let begin = |body: &str, id: &str| -> HttpRequest {
        start(NAME, body.to_owned()).with_query("runId", id)
    };
    let (code, _) = json_of(&host.start(NAME, &begin("", "none")).await);
    assert_eq!(code, 400);
    assert_eq!(host.start(NAME, &begin("null", "root")).await.status, 202);
    host.work().await;
    assert_eq!(host.outputs("root"), [Value::Null]);
}
