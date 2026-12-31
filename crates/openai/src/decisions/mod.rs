//! The client of the Decisions API: closed questions with probabilities as answers.

mod answer;
mod question;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::decision::{
    DecisionClient, DecisionClientInfo, DecisionKind, DecisionOptions, DecisionRequest,
    DecisionResponse,
};
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use bytes::Bytes;
use http::header::{ACCEPT, HeaderValue};
use serde_json::Value;

use crate::client::{Api, ClientBuilder, Sender, Service};
use crate::errors::of_service;
use crate::request::OpenAi;
use crate::request::item::not_empty;

/// The settings of the Decisions API.
static DECISIONS: Api = Api {
    openai_models: &["OPENAI_DECISION_MODEL", "OPENAI_MODEL"],
    azure_models: &["AZURE_OPENAI_DECISION_MODEL", "AZURE_OPENAI_MODEL"],
    azure_version: "preview",
    by_deployment: false,
};

/// The options that go into the body as they are.
const OPTIONS: [&str; 3] = [
    "prompt_cache_key",
    "prompt_cache_options",
    "safety_identifier",
];

/// A client of the Decisions API.
///
/// A clone is the same client. All questions of a call go out in one request.
///
/// - A state that is an object goes out as JSON, a text as text, and any other value as the text of its JSON.
/// - The contents can be texts and images. An image can have the property `detail`: how exactly the model looks at it.
/// - The description of a candidate or of a level can only be text.
/// - An answer to a choice or to a score has the property `confidence`, when the service gives it.
///
/// The options `prompt_cache_key`, `prompt_cache_options` and `safety_identifier` go into [`DecisionOptions::with`]. The options
/// `extra_headers`, `extra_query` and `timeout` (in seconds) are about this one request, as for the other clients. The client does not
/// send another option. A service with more options needs a [`DecisionDialect`].
///
/// ```no_run
/// use agent_framework_core::decision::{
///     DecisionClient, DecisionOptions, DecisionQuestion, DecisionRequest,
/// };
/// use agent_framework_openai::decisions::OpenAiDecisionClient;
///
/// # async fn run() -> Result<(), agent_framework_core::types::Error> {
/// // The model and the key come from OPENAI_DECISION_MODEL or OPENAI_MODEL, and OPENAI_API_KEY.
/// let client = OpenAiDecisionClient::from_environment()?;
/// let damaged = DecisionQuestion::binary("damaged", "Does the customer report a damaged item?");
/// let request = DecisionRequest::new([damaged])?.contents("The screen is broken.");
/// let response = client.decide(&request, &DecisionOptions::new()).await?;
/// println!("{:?}", response.answer("damaged")?.value());
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct OpenAiDecisionClient(Arc<Inner>);

struct Inner {
    sender: Sender,
    dialect: Arc<dyn DecisionDialect>,
}

/// Changes requests and errors for a service that speaks this API with differences. Each method has the behavior of `OpenAI` as its
/// default.
pub trait DecisionDialect: Send + Sync {
    /// Changes the body of the request, for example to add an option that only this service has.
    ///
    /// # Errors
    ///
    /// The service cannot take one of the options. Then nothing is sent.
    fn body(&self, options: &DecisionOptions, body: &mut JsonMap) -> Result<()> {
        let _ = (options, body);
        Ok(())
    }

    /// Changes an error of the service or of the connection, for example its text.
    fn explain(&self, error: Error) -> Error {
        error
    }
}

impl DecisionDialect for OpenAi {}

/// What a builder has only for the Decisions API.
#[derive(Default)]
pub struct DecisionsApi {
    dialect: Option<Arc<dyn DecisionDialect>>,
}

/// Makes an [`OpenAiDecisionClient`].
pub type OpenAiDecisionClientBuilder = ClientBuilder<DecisionsApi>;

impl OpenAiDecisionClientBuilder {
    /// Changes requests and errors for a service that speaks this API in its own way.
    #[must_use]
    pub fn dialect(mut self, dialect: impl DecisionDialect + 'static) -> Self {
        self.own.dialect = Some(Arc::new(dialect));
        self
    }

    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// A setting is missing, or two settings exclude each other.
    pub fn build(self) -> Result<OpenAiDecisionClient> {
        let (sender, own) = self.connect(&DECISIONS)?;
        Ok(OpenAiDecisionClient(Arc::new(Inner {
            sender,
            dialect: own.dialect.unwrap_or_else(|| Arc::new(OpenAi)),
        })))
    }
}

impl OpenAiDecisionClient {
    /// Starts to make a client.
    #[must_use]
    pub fn builder() -> OpenAiDecisionClientBuilder {
        OpenAiDecisionClientBuilder::default()
    }

    /// A client with all its settings from the environment of the process.
    ///
    /// # Errors
    ///
    /// A setting is missing.
    pub fn from_environment() -> Result<Self> {
        Self::builder().build()
    }

    /// The settings that the client found. There is no key in them.
    #[must_use]
    pub fn service(&self) -> &Service {
        &self.0.sender.service
    }

    /// The model, when a request names none.
    #[must_use]
    pub fn model(&self) -> Option<&str> {
        self.service().model.as_deref()
    }
}

impl Inner {
    async fn decide(
        &self,
        request: &DecisionRequest,
        options: &DecisionOptions,
    ) -> Result<DecisionResponse> {
        if request.state.is_none() && request.contents.is_empty() {
            let text = "The Decisions API needs a state, contents, or both.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        let own = not_empty(options.model.as_deref());
        let model = own.or(self.sender.service.model.as_deref());
        let mut body = question::body(request)?;
        // The service says what is wrong when there is no model.
        body.insert("model".to_owned(), model.map_or(Value::Null, Value::from));
        let extra = &options.additional_properties;
        for name in OPTIONS {
            if let Some(value) = extra.get(name).filter(|value| !value.is_null()) {
                body.insert(name.to_owned(), value.clone());
            }
        }
        self.dialect.body(options, &mut body)?;
        let answer = self.send(model, serde_json::to_vec(&body)?, extra).await;
        let answer = answer.and_then(|body| answer::read(&body, request.questions()));
        answer.map_err(|error| self.dialect.explain(error))
    }

    async fn send(&self, model: Option<&str>, body: Vec<u8>, extra: &JsonMap) -> Result<Bytes> {
        let send = async {
            let mut request = self.sender.post("decisions", model, body, extra)?;
            let json = HeaderValue::from_static("application/json");
            request.headers.entry(ACCEPT).or_insert(json);
            self.sender.body(self.sender.send(request).await?).await
        };
        let answer: Result<_> = send.await;
        answer.map_err(|error| of_service(error, "answer the questions"))
    }
}

impl DecisionClient for OpenAiDecisionClient {
    fn decide<'a>(
        &'a self,
        request: &'a DecisionRequest,
        options: &'a DecisionOptions,
    ) -> BoxFuture<'a, Result<DecisionResponse>> {
        Box::pin(self.0.decide(request, options))
    }

    fn info(&self) -> DecisionClientInfo {
        let service = self.service();
        let kinds = [
            DecisionKind::Binary,
            DecisionKind::Choice,
            DecisionKind::Score,
        ];
        let mut info = DecisionClientInfo::new(service.provider).supported_kinds(kinds);
        info.url.clone_from(&service.url);
        info.default_model.clone_from(&service.model);
        info
    }
}

impl fmt::Debug for OpenAiDecisionClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("OpenAiDecisionClient")
            .field(self.service())
            .finish()
    }
}
