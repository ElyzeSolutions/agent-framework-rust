//! One call: from the request to the start of the answer.

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{ChatRequest, ChatStream, Delivery};
use agent_framework_transport::{TransportRequest, TransportResponse};
use http::Method;
use http::header::{ACCEPT, CONTENT_TYPE, HeaderValue};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

use super::{Connection, Inner};
use crate::request;
use crate::response::{AnswerContext, no_answer, read_body, read_events, service_error};

/// An answer can hold images.
const LONGEST_BODY: usize = 256 * 1024 * 1024;
const LONGEST_ERROR: usize = 1024 * 1024;

const IN_A_PATH: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

const JSON: HeaderValue = HeaderValue::from_static("application/json");

impl Inner {
    /// Sends the request and waits for the head of the answer.
    pub(super) async fn open(&self, request: ChatRequest) -> Result<ChatStream> {
        let streamed = request.delivery == Delivery::Streamed;
        let (request, model) = self.write(request)?;
        let answer = self.connection.send(request, &model).await?;
        let context = AnswerContext::new(model, &answer.headers);
        if streamed {
            return Ok(read_events(answer.body, context));
        }
        let body = answer.body.read(LONGEST_BODY).await.map_err(no_answer)?;
        read_body(&body, &context).map(ChatStream::from_response)
    }

    /// Writes the HTTP request. After it, nothing holds the messages any more.
    fn write(&self, request: ChatRequest) -> Result<(TransportRequest, String)> {
        let streamed = request.delivery == Delivery::Streamed;
        let body = request::write(&request, self.model.as_deref())?;
        let (operation, accept) = if streamed {
            ("converse-stream", "application/vnd.amazon.eventstream")
        } else {
            ("converse", "application/json")
        };
        let path = model_path(&body.model, operation)?;
        let mut out = TransportRequest::new(Method::POST, path, body.to_bytes()?);
        out.headers.insert(CONTENT_TYPE, JSON);
        out.headers.insert(ACCEPT, HeaderValue::from_static(accept));
        out.call.model = Some(body.model.as_str().into());
        out.call.streamed = streamed;
        out.call.run_id = Some(request.call.run_id).filter(|id| !id.is_empty());
        out.call.call_index = Some(request.call.index).filter(|index| *index > 0);
        out.call.deadline = request.call.deadline;
        out.call.idle_timeout = self.connection.idle_timeout;
        out.call.context = request.call.values.typed().clone();
        Ok((out, body.model))
    }
}

impl Connection {
    /// Sends a request. A status that is no success is an error.
    pub(crate) async fn send(
        &self,
        request: TransportRequest,
        model: &str,
    ) -> Result<TransportResponse> {
        let answer = self.transport.send(request).await.map_err(no_answer)?;
        if answer.status.is_success() {
            return Ok(answer);
        }
        // The status says enough when the body breaks.
        let body = answer.body.read(LONGEST_ERROR).await.unwrap_or_default();
        Err(service_error(answer.status, &answer.headers, &body, model))
    }

    /// Asks a model with a body of its own form and gives the body of the answer.
    pub(crate) async fn invoke(&self, model: &str, body: Vec<u8>) -> Result<bytes::Bytes> {
        let path = model_path(model, "invoke")?;
        let mut out = TransportRequest::new(Method::POST, path, body);
        out.headers.insert(CONTENT_TYPE, JSON);
        out.headers.insert(ACCEPT, JSON);
        out.call.model = Some(model.into());
        let answer = self.send(out, model).await?;
        answer.body.read(LONGEST_BODY).await.map_err(no_answer)
    }
}

fn model_path(model: &str, operation: &str) -> Result<String> {
    // A name of only dots would mean another folder.
    if model.bytes().all(|byte| byte == b'.') {
        let text = "The id of a Bedrock model must have letters.";
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    let model = utf8_percent_encode(model, IN_A_PATH);
    Ok(format!("model/{model}/{operation}"))
}
