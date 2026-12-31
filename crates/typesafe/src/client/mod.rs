//! The chat client.

mod builder;
mod options;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{
    ChatResponse, Content, FinishReason, JsonMap, Message, Raw, Result, Role, ShownUri,
};
use agent_framework_core::{ChatClient, ChatRequest, ChatStream, ClientInfo, Delivery, ToolMode};
use agent_framework_transport::{Transport, TransportRequest};
use http::Method;
use http::header::{ACCEPT, CONTENT_TYPE, HeaderValue};
use serde_json::json;

pub use builder::TypeSafeChatClientBuilder;

use crate::errors::{REQUEST_ID, no_answer, refusal, wrong_answer, wrong_request};
use crate::plan::{PreviousCalls, ToolCallPlan, refuse_reserved};
use crate::state::{previous_calls, state, text};
use crate::{Questions, SystemOneResponse, USUAL_MODEL};

const PATH: &str = "v1/systemone";
const LONGEST_BODY: usize = 64 * 1024 * 1024;

/// A chat client of `TypeSafe` AI.
///
/// The response format of a request has the [`Questions`]. The answer has a [`SystemOneResponse`] in its `raw`, and the same as JSON in its
/// text. There are no streams, no free texts and no images. A clone is the same client.
///
/// The model can call one tool at a time, and only tools that [`plan`](crate::plan) can turn into questions.
#[derive(Clone)]
pub struct TypeSafeChatClient(Arc<Inner>);

struct Inner {
    transport: Arc<dyn Transport>,
    /// `None` when the program gave the transport.
    service_url: Option<String>,
    info: ClientInfo,
    model: Option<String>,
    questions: Option<Questions>,
    tool_calls: usize,
}

/// A request before it is sent.
struct Prepared {
    body: JsonMap,
    model: String,
    questions: Questions,
    plan: Option<ToolCallPlan>,
}

impl TypeSafeChatClient {
    /// Starts to make a client.
    #[must_use]
    pub fn builder() -> TypeSafeChatClientBuilder {
        TypeSafeChatClientBuilder::default()
    }

    /// A client with all its settings from the environment of the process.
    ///
    /// # Errors
    ///
    /// `TYPESAFE_API_KEY` is missing.
    pub fn from_environment() -> Result<Self> {
        Self::builder().build()
    }

    /// The model, when a request names none.
    #[must_use]
    pub fn model(&self) -> Option<&str> {
        self.0.model.as_deref()
    }

    /// The address of the service. `None` when the program gave the transport.
    #[must_use]
    pub fn service_url(&self) -> Option<String> {
        let url = self.0.service_url.as_ref()?;
        Some(format!("{url}/{PATH}"))
    }

    /// Writes the body of a request and sends nothing. So a program can look at it.
    ///
    /// # Errors
    ///
    /// The same ones that the request would give before it is sent.
    pub fn prepare(&self, request: &ChatRequest) -> Result<JsonMap> {
        self.plan(request).map(|prepared| prepared.body)
    }

    fn plan(&self, request: &ChatRequest) -> Result<Prepared> {
        let chosen = &request.options;
        options::check(chosen)?;
        let questions = match (&chosen.response_format, &self.0.questions) {
            (None, Some(questions)) => questions.clone(),
            (format, _) => Questions::read(format.as_ref(), "response_format")?,
        };
        refuse_reserved(&questions)?;
        let choice = chosen.tool_choice.clone().unwrap_or_default();
        let previous = previous_calls(request);
        let count: usize = previous.values().map(Vec::len).sum();
        let is_done = choice.mode() == ToolMode::Auto && count >= self.0.tool_calls;
        let plan = if is_done {
            None
        } else {
            let previous: &PreviousCalls = &previous;
            ToolCallPlan::new(&chosen.tools, &choice, &questions, previous)?
        };
        let state = state(request)?;
        let model = chosen.model.as_deref().filter(|model| !model.is_empty());
        let model = model.or(self.model()).unwrap_or(USUAL_MODEL).to_owned();
        let mut all = questions.clone();
        if let Some(plan) = &plan {
            all.extend(plan.questions());
        }
        let body = [
            ("state", state),
            ("model", model.as_str().into()),
            ("questions", all.to_json().into()),
        ];
        let body = body.map(|(name, value)| (name.to_owned(), value));
        Ok(Prepared {
            body: body.into_iter().collect(),
            model,
            questions,
            plan,
        })
    }

    async fn ask(self, request: ChatRequest) -> Result<ChatStream> {
        if request.delivery == Delivery::Streamed {
            let text = "TypeSafe System One does not support streaming responses.";
            return Err(wrong_request(text));
        }
        let prepared = self.plan(&request)?;
        let body = serde_json::to_vec(&prepared.body)?;
        let mut out = TransportRequest::new(Method::POST, PATH, body);
        let json = HeaderValue::from_static("application/json");
        out.headers.insert(CONTENT_TYPE, json.clone());
        out.headers.insert(ACCEPT, json);
        out.call.model = Some(prepared.model.as_str().into());
        out.call.run_id = Some(Arc::clone(&request.call.run_id)).filter(|id| !id.is_empty());
        out.call.call_index = Some(request.call.index).filter(|index| *index > 0);
        out.call.deadline = request.call.deadline;
        out.call.context = request.call.values.typed().clone();
        let answer = self.0.transport.send(out).await.map_err(no_answer)?;
        if !answer.status.is_success() {
            return Err(refusal(answer).await);
        }
        let id = answer.headers.get(REQUEST_ID);
        let id = id.and_then(|id| id.to_str().ok()).map(str::to_owned);
        let body = answer.body.read(LONGEST_BODY).await.map_err(no_answer)?;
        let mut answer = SystemOneResponse::read(&body)?;
        answer.request_id = id;
        let answer = read(&request, &prepared, answer)?;
        Ok(ChatStream::from_response(answer))
    }
}

fn read(
    request: &ChatRequest,
    prepared: &Prepared,
    mut answer: SystemOneResponse,
) -> Result<ChatResponse> {
    let call = match &prepared.plan {
        Some(plan) => plan.read(&answer)?,
        None => None,
    };
    let is_call = call.is_some();
    let content = if let Some((name, arguments)) = call {
        let id = format!("typesafe-{}", uuid::Uuid::new_v4().simple());
        Content::function_call(id, name, arguments)
    } else {
        let is_missing = |name: &&str| !answer.answers.contains_key(*name);
        let missing: Vec<_> = prepared.questions.names().filter(is_missing).collect();
        if !missing.is_empty() {
            let names = missing.join(", ");
            let text = format!("TypeSafe response is missing configured answers: {names}.");
            return Err(wrong_answer(text));
        }
        answer
            .answers
            .retain(|name, _| prepared.questions.get(name).is_some());
        Content::text(text(request, &answer)?)
    };
    Ok(ChatResponse {
        response_id: answer.request_id.clone(),
        model: Some(answer.model.clone()),
        finish_reason: Some(if is_call {
            FinishReason::TOOL_CALLS
        } else {
            FinishReason::STOP
        }),
        usage_details: answer.usage.details(),
        raw: if is_call {
            Raw::default()
        } else {
            Raw::new(answer)
        },
        ..ChatResponse::new(vec![Message::new(Role::ASSISTANT, vec![content])])
    })
}

impl ChatClient for TypeSafeChatClient {
    fn info(&self) -> &ClientInfo {
        &self.0.info
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        let stop = request.call.stop.clone();
        let mut stream = ChatStream::from_future(self.clone().ask(request));
        stream.follow(&stop);
        stream
    }
}

impl fmt::Debug for TypeSafeChatClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let url = self.0.service_url.as_deref().unwrap_or_default();
        f.debug_struct("TypeSafeChatClient")
            .field("model", &self.0.model)
            .field("service_url", &ShownUri(url))
            .field(
                "questions",
                &json!(self.0.questions.as_ref().map(Questions::len)),
            )
            .finish_non_exhaustive()
    }
}
