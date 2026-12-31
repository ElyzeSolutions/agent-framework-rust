mod answers;
mod errors;
mod requests;

use agent_framework_core::types::Error;
use agent_framework_declarative::{HttpRequestHandler, WorkflowFactory};
use serde_json::{Value, json};

use crate::support::flow::{Flow, Ran};

const URL: &str = "https://api.example.test/items";

/// A workflow of one request with these fields.
fn flow(handler: impl HttpRequestHandler + 'static, fields: Value) -> Flow {
    Flow::with(factory(handler), definition(fields))
}

fn factory(handler: impl HttpRequestHandler + 'static) -> WorkflowFactory {
    WorkflowFactory::new().http_request_handler(handler)
}

fn definition(fields: Value) -> Value {
    let mut action = json!({"kind": "HttpRequestAction", "id": "http_action", "url": URL});
    let Value::Object(fields) = fields else {
        panic!("the fields must be an object")
    };
    action.as_object_mut().unwrap().extend(fields);
    json!({"name": "http_test", "actions": [action]})
}

async fn run(handler: impl HttpRequestHandler + 'static, fields: Value) -> Ran {
    flow(handler, fields).run(json!({})).await
}

async fn fails(handler: impl HttpRequestHandler + 'static, fields: Value) -> Error {
    let ran = flow(handler, fields).try_run(json!({})).await;
    ran.err().expect("the request must fail")
}
