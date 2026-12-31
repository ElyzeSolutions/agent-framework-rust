//! What the app gives back to the Functions host.

use http::StatusCode;
use serde_json::{Map, Value, json};

use crate::HttpReply;
use crate::manifest::RESPONSE;

/// The end of one call of the host.
#[derive(Debug)]
pub(crate) enum Outcome {
    /// An answer for the caller of a function with HTTP.
    Http(HttpReply),
    /// The value of a function without HTTP.
    Value(Value),
    /// The function failed. The host sees only that: its log is no place for a text of a person.
    Failed,
}

impl Outcome {
    /// The status and the body for the host. Each status but 2xx is a failed function.
    pub(crate) fn into_parts(self) -> (StatusCode, String) {
        let body = match self {
            Self::Http(reply) => json!({
                "Outputs": {RESPONSE: output(reply)}, "Logs": [], "ReturnValue": null,
            }),
            Self::Value(value) => json!({"Outputs": {}, "Logs": [], "ReturnValue": value}),
            Self::Failed => {
                let body = json!({"error": "The function failed."});
                return (StatusCode::INTERNAL_SERVER_ERROR, body.to_string());
            }
        };
        (StatusCode::OK, body.to_string())
    }
}

fn output(reply: HttpReply) -> Value {
    let mut headers = Map::new();
    headers.insert(
        "Content-Type".to_owned(),
        format!("{}; charset=utf-8", reply.content_type).into(),
    );
    let more = reply.headers.into_iter();
    headers.extend(more.map(|(name, value)| (name.to_owned(), value.into())));
    json!({
        "statusCode": reply.status.as_u16().to_string(),
        "body": reply.body,
        "headers": headers,
    })
}
