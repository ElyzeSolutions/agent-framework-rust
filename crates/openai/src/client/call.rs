//! One call: from the request to the start of the answer.

use agent_framework_core::telemetry::names;
use agent_framework_core::types::{ContinuationToken, Error, ErrorKind, Result};
use agent_framework_core::{ChatRequest, ChatStream, Delivery};
use agent_framework_transport::TransportRequest;
use http::Method;
use serde_json::Value;
use tracing::Span;

use super::send::describe;
use super::{Inner, wire};
use crate::request::local_shell_name;
use crate::response::{AnswerContext, read_body, read_events};

impl Inner {
    /// Sends the request and waits for the head of the answer.
    pub(super) async fn open(&self, request: ChatRequest) -> Result<ChatStream> {
        let streamed = request.delivery == Delivery::Streamed;
        // Only the span of a request to a model has this field. Any other span ignores it.
        Span::current().record(names::OPENAI_API_TYPE, "responses");
        let (written, mut context) = self.write(&request)?;
        // The messages can be large, and the answer can take minutes.
        drop(request);
        let mut answer = self.sender.send(written).await?;
        context.headers = std::mem::take(&mut answer.headers);
        if streamed {
            return Ok(read_events(answer.body, context));
        }
        let body = self.sender.body(answer).await?;
        read_body(&body, &context).map(ChatStream::from_response)
    }

    /// Writes the HTTP request.
    fn write(&self, request: &ChatRequest) -> Result<(TransportRequest, AnswerContext)> {
        let options = &request.options;
        let mut context = AnswerContext {
            store: options
                .store
                .or_else(|| options.extra.get("store")?.as_bool()),
            hook: self.hook.as_ref().map(|make| make()),
            local_shell: local_shell_name(&options.tools).map(str::to_owned),
            ..AnswerContext::default()
        };
        let mut out = if let Some(token) = &options.continuation_token {
            options.validate()?;
            let id = response_id(token.0.get("response_id"))?;
            context.continues = Some(id.to_owned());
            let path = format!("responses/{}", wire::encoded(id));
            let mut query = Vec::new();
            if request.delivery == Delivery::Streamed {
                query.push(("stream".to_owned(), "true".to_owned()));
                query.extend(position(token)?);
            }
            let sender = &self.sender;
            sender.request(Method::GET, &path, query, Vec::new(), &options.extra)?
        } else {
            let body = self.prepare(request)?;
            let model = body.fields.get("model").and_then(Value::as_str);
            let sender = &self.sender;
            sender.post("responses", model, body.to_bytes()?, &options.extra)?
        };
        describe(&mut out, request);
        let own = || options.model.clone().or_else(|| self.model());
        context.model = out.call.model.as_deref().map(str::to_owned).or_else(own);
        out.call.model = context.model.clone().map(Into::into);
        Ok((out, context))
    }

    fn model(&self) -> Option<String> {
        self.sender.service.model.clone()
    }
}

fn response_id(id: Option<&Value>) -> Result<&str> {
    // A name of only dots would mean another folder.
    let id = id
        .and_then(Value::as_str)
        .filter(|id| id.bytes().any(|byte| byte != b'.'));
    id.ok_or_else(|| wrong("continuation_token requires a response_id."))
}

/// Where a stream goes on: after the event with this number. A token without it asks for the whole stream.
fn position(token: &ContinuationToken) -> Result<Option<(String, String)>> {
    let Some(number) = token.0.get("sequence_number").filter(|it| !it.is_null()) else {
        return Ok(None);
    };
    let number = number.as_u64();
    let number = number.ok_or_else(|| wrong("The sequence_number of a token must be a number."))?;
    Ok(Some(("starting_after".to_owned(), number.to_string())))
}

fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::ChatClientInvalidRequest, text)
}
