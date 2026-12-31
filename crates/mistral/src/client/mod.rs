//! The chat client.

mod builder;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{JsonMap, Result, ShownUri};
use agent_framework_core::{ChatClient, ChatRequest, ChatStream, ClientInfo, Delivery};
use agent_framework_transport::TransportResponse;
use http::header::CONTENT_TYPE;

pub use builder::MistralChatClientBuilder;

use crate::connection::Connection;
use crate::request;
use crate::response::{read_stream, read_whole};

/// A chat client of Mistral AI.
///
/// A clone is the same client. One client serves many conversations at the same time.
///
/// Options that the framework does not know go into `extra` of the options, with the names of the API: `safe_prompt`, `prompt_mode`,
/// `reasoning_effort`, `prediction`, `guardrails`, `prompt_cache_key`, `service_tier`, `top_k`, `min_tokens` and others.
#[derive(Clone)]
pub struct MistralChatClient(Arc<Inner>);

struct Inner {
    connection: Connection,
    info: ClientInfo,
    model: Option<String>,
}

impl MistralChatClient {
    /// Starts to make a client.
    #[must_use]
    pub fn builder() -> MistralChatClientBuilder {
        MistralChatClientBuilder::default()
    }

    /// A client with all its settings from the environment of the process.
    ///
    /// # Errors
    ///
    /// `MISTRAL_API_KEY` is missing.
    pub fn from_environment() -> Result<Self> {
        Self::builder().build()
    }

    /// The model, when a request names none.
    #[must_use]
    pub fn model(&self) -> Option<&str> {
        self.0.model.as_deref()
    }

    /// The address of the API, without a slash at the end.
    #[must_use]
    pub fn service_url(&self) -> &str {
        &self.0.connection.service_url
    }

    /// Writes the body of a request and sends nothing. So a program can look at it.
    ///
    /// # Errors
    ///
    /// The same ones that the request would give before it is sent.
    pub fn prepare(&self, request: &ChatRequest) -> Result<JsonMap> {
        request::write(request, self.0.model.as_deref())
    }
}

impl ChatClient for MistralChatClient {
    fn info(&self) -> &ClientInfo {
        &self.0.info
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        let stop = request.call.stop.clone();
        let mut stream = ChatStream::from_future(open(self.clone(), request));
        stream.follow(&stop);
        stream
    }
}

/// Sends the request and waits for the head of the answer.
async fn open(client: MistralChatClient, request: ChatRequest) -> Result<ChatStream> {
    let streamed = request.delivery == Delivery::Streamed;
    let connection = &client.0.connection;
    let body = client.prepare(&request)?;
    let mut out = connection.request("v1/chat/completions", &body)?;
    let call = &mut out.call;
    call.model = body
        .get("model")
        .and_then(|model| Some(model.as_str()?.into()));
    call.streamed = streamed;
    call.run_id = Some(request.call.run_id).filter(|id| !id.is_empty());
    call.call_index = Some(request.call.index).filter(|index| *index > 0);
    call.deadline = request.call.deadline;
    call.context = request.call.values.typed().clone();
    let failure = request::failure(streamed);
    let model = call.model.clone();
    // After this line nothing holds the messages any more.
    drop((body, request.messages));
    let answer = connection.send(out, failure).await?;
    if streamed && !is_json(&answer) {
        return Ok(read_stream(answer.body, failure));
    }
    let answer = read_whole(answer.body, failure, model).await?;
    Ok(ChatStream::from_response_with(answer, move |answer| {
        if streamed {
            answer.to_updates()
        } else {
            Vec::new()
        }
    }))
}

/// A gateway can answer without a stream.
fn is_json(answer: &TransportResponse) -> bool {
    let kind = answer.headers.get(CONTENT_TYPE);
    kind.is_some_and(|kind| kind.as_bytes().starts_with(b"application/json"))
}

impl fmt::Debug for MistralChatClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MistralChatClient")
            .field("model", &self.0.model)
            .field("service_url", &ShownUri(&self.0.connection.service_url))
            .finish_non_exhaustive()
    }
}
