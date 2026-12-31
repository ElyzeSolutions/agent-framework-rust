//! The chat client.

mod builder;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{JsonMap, Result, ShownUri};
use agent_framework_core::{ChatClient, ChatRequest, ChatStream, ClientInfo, Delivery};

pub use builder::OllamaChatClientBuilder;

use crate::connection::Connection;
use crate::request;
use crate::response::{read_stream, read_whole};

/// A chat client of a server of Ollama.
///
/// A clone is the same client. One client serves many conversations at the same time.
///
/// Options that the framework does not know go into `extra` of the options: `think`, `keep_alive`, `logprobs`, `top_logprobs`, and
/// the ones of the model like `top_k` or `num_ctx`. A map with the name `options` can hold any other option of the model.
#[derive(Clone)]
pub struct OllamaChatClient(Arc<Inner>);

struct Inner {
    connection: Connection,
    info: ClientInfo,
    model: String,
}

impl OllamaChatClient {
    /// Starts to make a client.
    #[must_use]
    pub fn builder() -> OllamaChatClientBuilder {
        OllamaChatClientBuilder::default()
    }

    /// A client with all its settings from the environment of the process.
    ///
    /// # Errors
    ///
    /// `OLLAMA_MODEL` is missing.
    pub fn from_environment() -> Result<Self> {
        Self::builder().build()
    }

    /// The model, when a request names none.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.0.model
    }

    /// The address of the server, without a slash at the end.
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
        request::write(request, &self.0.model)
    }
}

impl ChatClient for OllamaChatClient {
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
async fn open(client: OllamaChatClient, request: ChatRequest) -> Result<ChatStream> {
    let streamed = request.delivery == Delivery::Streamed;
    let connection = &client.0.connection;
    let body = client.prepare(&request)?;
    let mut out = connection.request("api/chat", &body)?;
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
    // After this line nothing holds the messages any more.
    drop((body, request.messages));
    let answer = connection.send(out, failure).await?;
    if streamed {
        Ok(read_stream(answer.body, failure))
    } else {
        let answer = read_whole(answer.body, failure).await?;
        Ok(ChatStream::from_response(answer))
    }
}

impl fmt::Debug for OllamaChatClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OllamaChatClient")
            .field("model", &self.0.model)
            .field("service_url", &ShownUri(&self.0.connection.service_url))
            .finish_non_exhaustive()
    }
}
