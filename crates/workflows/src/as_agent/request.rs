//! A request of a workflow, as a content for the caller of an agent.

use agent_framework_core::types::{
    Arguments, Content, Error, ErrorKind, FunctionCall, JsonMap, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::WorkflowAgent;
use crate::RequestInfo;

/// The arguments of the function call for a request that has no content of its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(into = "JsonMap", try_from = "JsonMap")]
#[non_exhaustive]
pub struct RequestInfoArguments {
    /// The id for the answer. The call has the same id.
    pub request_id: String,
    /// The request.
    pub request_event: RequestInfo,
}

impl TryFrom<JsonMap> for RequestInfoArguments {
    type Error = Error;

    fn try_from(mut map: JsonMap) -> Result<Self> {
        let refuse = |text| Err(Error::new(ErrorKind::InvalidValue, text));
        let (Some(id), Some(event)) = (map.remove("request_id"), map.remove("request_event"))
        else {
            return refuse(
                "Invalid payload for RequestInfoArguments. 'request_id' and 'request_event' are required.",
            );
        };
        let request_id: String = serde_json::from_value(id)?;
        if request_id.is_empty() {
            return refuse("request_id cannot be empty.");
        }
        Ok(Self {
            request_id,
            request_event: serde_json::from_value(event)?,
        })
    }
}

impl From<RequestInfoArguments> for JsonMap {
    fn from(arguments: RequestInfoArguments) -> Self {
        let RequestInfo {
            request_id,
            source_executor_id,
            data,
            response_type,
        } = &arguments.request_event;
        // A value without a JSON form cannot be shown. The request still has its id, so the caller can answer it.
        let data = serde_json::to_value(data).unwrap_or(Value::Null);
        let event = serde_json::json!({
            "type": "request_info",
            "request_id": request_id,
            "source_executor_id": source_executor_id,
            "data": data,
            "response_type": response_type,
        });
        Self::from_iter([
            ("request_id".to_owned(), arguments.request_id.into()),
            ("request_event".to_owned(), event),
        ])
    }
}

/// The content that asks the caller. A content that needs an answer goes to the caller as it is.
pub(super) fn ask(request: &RequestInfo) -> Content {
    if let Some(own) = request.data.exact::<Content>()
        && own.user_input_request
        && own.as_text().is_none()
    {
        return own;
    }
    let arguments = RequestInfoArguments {
        request_id: request.request_id.clone(),
        request_event: request.clone(),
    };
    FunctionCall::new(
        request.request_id.clone(),
        WorkflowAgent::REQUEST_FUNCTION,
        Arguments::Map(arguments.into()),
    )
    .into()
}
