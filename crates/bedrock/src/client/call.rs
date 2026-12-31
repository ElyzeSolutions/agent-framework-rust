//! One call: from the request to the start of the answer.

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{ChatRequest, ChatStream, Delivery};
use agent_framework_transport::{
    ServiceError, TransportError, TransportRequest, TransportResponse,
};
use bytes::Bytes;
use http::Method;
use http::header::{ACCEPT, CONTENT_TYPE, HeaderValue};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

use super::{Connection, Inner};
use crate::request;
use crate::response::{AnswerContext, no_answer, read_body, read_error, read_events, refused};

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
        let answer = self.connection.send(request).await.map_err(no_answer)?;
        let answer = answer.map_err(|cause| refused(cause, &model))?;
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
    /// Sends a request. A status that is no success is a refusal of the service.
    async fn send(
        &self,
        request: TransportRequest,
    ) -> Result<Result<TransportResponse, ServiceError>, TransportError> {
        mark_feature_used(features::BEDROCK);
        let answer = self.transport.send(request).await?;
        if answer.status.is_success() {
            return Ok(Ok(answer));
        }
        // The status says enough when the body breaks.
        let body = answer.body.read(LONGEST_ERROR).await.unwrap_or_default();
        Ok(Err(read_error(answer.status, &answer.headers, &body)))
    }

    /// Asks an embedding model with a body of its own form and gives the body of the answer.
    pub(crate) async fn invoke(&self, model: &str, body: Vec<u8>) -> Result<Bytes> {
        let path = model_path(model, "invoke")?;
        let mut out = TransportRequest::new(Method::POST, path, body);
        out.headers.insert(CONTENT_TYPE, JSON);
        out.headers.insert(ACCEPT, JSON);
        out.call.model = Some(model.into());
        let failed = |cause: TransportError| no_vectors(ErrorKind::Integration, cause);
        let answer = self.send(out).await.map_err(failed)?;
        let answer = answer.map_err(|cause| {
            let kind = match cause.status.map_or(0, |status| status.as_u16()) {
                401 | 403 => ErrorKind::IntegrationInvalidAuth,
                429 => ErrorKind::Integration,
                400..500 => ErrorKind::IntegrationInvalidRequest,
                _ => ErrorKind::Integration,
            };
            no_vectors(kind, cause)
        })?;
        answer.body.read(LONGEST_BODY).await.map_err(failed)
    }
}

fn no_vectors(kind: ErrorKind, cause: impl std::error::Error + Send + Sync + 'static) -> Error {
    let text = format!("Bedrock embeddings request failed: {cause}");
    Error::new(kind, text).with_source(cause)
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
