//! One call: from the request to the start of the answer.

use std::sync::Arc;

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{ChatRequest, ChatStream, Delivery};
use agent_framework_transport::{Body, TransportRequest, TransportResponse};
use http::Method;
use http::header::{ACCEPT, CONTENT_TYPE, HeaderValue};
use serde_json::Value;

use super::Inner;
use crate::response::{CHAT, Next, Reader, Tokens, Whole, confirmed, read_stream, unreadable};

/// An answer can hold images.
const LONGEST_BODY: usize = 256 * 1024 * 1024;

/// A request that can be sent again to get the next piece of its answer.
pub(crate) struct Call {
    pub(crate) client: Arc<Inner>,
    /// The model of the request.
    pub(crate) model: String,
    /// The client asks for the next piece of an answer that the service cut.
    pub(crate) may_go_on: bool,
    request: TransportRequest,
}

/// Sends the request and waits for the head of the answer.
pub(super) async fn open(client: Arc<Inner>, request: ChatRequest) -> Result<ChatStream> {
    let streamed = request.delivery == Delivery::Streamed;
    let call = Call::new(client, request)?;
    if streamed {
        let body = call.send(None).await?;
        return Ok(read_stream(body, call));
    }
    let mut whole = Whole::default();
    let mut followed = Tokens::default();
    let mut token: Option<String> = None;
    let answer = loop {
        let body = call.send(token.as_deref()).await?;
        let body = body.read(LONGEST_BODY).await;
        let body = body.map_err(|error| CHAT.no_answer(error))?;
        let piece: Value = serde_json::from_slice(&body).map_err(unreadable)?;
        if let Some(error) = CHAT.inside(&piece) {
            return Err(error);
        }
        match whole.add(piece, call.may_go_on) {
            Next::Piece(next) => {
                followed.follow(&next)?;
                token = Some(next);
            }
            Next::Done(answer) => break answer,
        }
    };
    let mut reader = Reader {
        signatures: &call.client.signatures,
        model: call.model.clone(),
    };
    let answer = confirmed(reader.whole(answer), true)?;
    Ok(ChatStream::from_response(answer))
}

impl Call {
    /// Writes the HTTP request. After it, nothing holds the messages any more.
    fn new(client: Arc<Inner>, request: ChatRequest) -> Result<Self> {
        let body = client.prepare(&request)?;
        let streamed = request.delivery == Delivery::Streamed;
        let method = if streamed {
            "streamGenerateContent?alt=sse"
        } else {
            "generateContent"
        };
        let path = client.connection.path(&body.model, method)?;
        let mut out = TransportRequest::new(Method::POST, path, body.to_bytes()?);
        let json = HeaderValue::from_static("application/json");
        let events = HeaderValue::from_static("text/event-stream");
        let accept = if streamed { events } else { json.clone() };
        out.headers.insert(CONTENT_TYPE, json);
        out.headers.insert(ACCEPT, accept);
        out.call.model = Some(body.model.as_str().into());
        out.call.streamed = streamed;
        out.call.run_id = Some(request.call.run_id).filter(|id| !id.is_empty());
        out.call.call_index = Some(request.call.index).filter(|index| *index > 0);
        out.call.deadline = request.call.deadline;
        out.call.idle_timeout = client.connection.idle_timeout;
        out.call.context = request.call.values.typed().clone();
        Ok(Self {
            client,
            model: body.model,
            may_go_on: body.may_go_on,
            request: out,
        })
    }

    /// Sends the request, or asks for the piece with this token.
    pub(crate) async fn send(&self, token: Option<&str>) -> Result<Body> {
        let mut request = self.request.clone();
        if let Some(token) = token {
            let mut body: JsonMap = serde_json::from_slice(&request.body)?;
            body.insert("continuationToken".to_owned(), token.into());
            request.body = serde_json::to_vec(&body)?.into();
        }
        let answer = self.client.connection.send(request).await;
        let answer = answer.map_err(|error| CHAT.no_answer(error))?;
        if !answer.status.is_success() {
            let refusal = CHAT.refusal(answer.status, answer.headers, answer.body);
            return Err(refusal.await);
        }
        if self.request.call.streamed && is_json(&answer) {
            return as_events(answer.body).await;
        }
        Ok(answer.body)
    }
}

/// A gateway can answer without a stream.
fn is_json(answer: &TransportResponse) -> bool {
    let kind = answer.headers.get(CONTENT_TYPE);
    kind.is_some_and(|kind| kind.as_bytes().starts_with(b"application/json"))
}

/// Makes events of an answer that is one object, or a list with the objects of a stream.
async fn as_events(body: Body) -> Result<Body> {
    let body = body.read(LONGEST_BODY).await;
    let body = body.map_err(|error| CHAT.no_answer(error))?;
    let answers = match serde_json::from_slice(&body).map_err(unreadable)? {
        Value::Array(answers) => answers,
        answer => vec![answer],
    };
    let events: Vec<_> = answers.iter().map(|it| format!("data: {it}\n\n")).collect();
    Ok(Body::full(events.concat()))
}
