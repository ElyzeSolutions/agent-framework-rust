//! A function that the host of the program runs, for example a browser: the workflow gives the call out and waits for the result.

use agent_framework_core::types::JsonMap;
use agent_framework_workflows::{DataType, WorkflowData};
use serde::{Deserialize, Serialize};

/// A call of a function that this program does not run itself. Answer it with a [`FunctionCallResponse`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FunctionCallRequest {
    /// The id of the question. The run of the workflow uses the same one.
    pub request_id: String,
    /// The name of the tool.
    pub function_name: String,
    /// The arguments of the call.
    pub arguments: JsonMap,
}

impl WorkflowData for FunctionCallRequest {
    fn data_type() -> DataType {
        DataType::named("function_call_request")
    }
}

/// What the function gave.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FunctionCallResponse {
    /// The value of the function.
    #[serde(default)]
    pub result: serde_json::Value,
    /// Why there is no value.
    #[serde(default)]
    pub error: Option<String>,
}

impl FunctionCallResponse {
    /// The function gave this value.
    pub fn result(value: impl Into<serde_json::Value>) -> Self {
        Self {
            result: value.into(),
            error: None,
        }
    }

    /// The function failed.
    pub fn failed(error: impl Into<String>) -> Self {
        Self {
            result: serde_json::Value::Null,
            error: Some(error.into()),
        }
    }
}

impl WorkflowData for FunctionCallResponse {
    fn data_type() -> DataType {
        DataType::named("function_call_response")
    }
}
