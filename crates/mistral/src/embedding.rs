//! The embedding client: texts become vectors.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::embedding::{
    Element, Embedding, EmbeddingClient, EmbeddingClientInfo, EmbeddingOptions, Embeddings, Vector,
};
use agent_framework_core::types::{
    Content, Error, ErrorKind, JsonMap, Result, ShownUri, UsageDetails,
};
use serde_json::Value;

use crate::connection::{Connection, ConnectionOptions, PROVIDER, connection_methods};
use crate::errors::Failure;

const LONGEST_BODY: usize = 256 * 1024 * 1024;
const FAILURE: Failure = Failure {
    what: "embeddings",
    failed: ErrorKind::Integration,
    wrong_login: ErrorKind::IntegrationInvalidAuth,
    wrong_request: ErrorKind::IntegrationInvalidRequest,
    wrong_answer: ErrorKind::IntegrationInvalidResponse,
};

/// An embedding client of Mistral AI.
///
/// ```no_run
/// use agent_framework_core::embedding::{EmbeddingClientExt, EmbeddingOptions};
/// use agent_framework_mistral::MistralEmbeddingClient;
///
/// # async fn run() -> Result<(), agent_framework_core::types::Error> {
/// let client = MistralEmbeddingClient::builder().model("codestral-embed").build()?;
/// let options = EmbeddingOptions::new().dimensions(1024);
/// let vector = client.embed_vector("When does the shop open?", &options).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct MistralEmbeddingClient(Arc<Inner>);

struct Inner {
    connection: Connection,
    model: String,
}

/// Makes an [`MistralEmbeddingClient`].
///
/// A setting that you do not give comes from the file of [`env_file`](Self::env_file), and then from the environment.
#[derive(Default)]
pub struct MistralEmbeddingClientBuilder {
    connection: ConnectionOptions,
    model: Option<String>,
}

impl MistralEmbeddingClientBuilder {
    connection_methods!();

    /// The model for a request that names none. Without it `MISTRAL_EMBEDDING_MODEL` counts.
    #[must_use]
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into()).filter(|model| !model.is_empty());
        self
    }

    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// There is no model or no key, or the address has a wrong form.
    pub fn build(self) -> Result<MistralEmbeddingClient> {
        let settings = self.connection.settings()?;
        let model = self.model.or_else(|| settings.text("embedding_model"));
        let model = settings.required("embedding_model", model)?;
        let connection = self.connection.open(&settings)?;
        Ok(MistralEmbeddingClient(Arc::new(Inner {
            connection,
            model,
        })))
    }
}

impl MistralEmbeddingClient {
    /// Starts to make a client.
    #[must_use]
    pub fn builder() -> MistralEmbeddingClientBuilder {
        MistralEmbeddingClientBuilder::default()
    }

    /// The model, when a request names none.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.0.model
    }

    /// The address of the API, without a slash at the end.
    #[must_use]
    pub fn service_url(&self) -> &str {
        &self.0.connection.service_url
    }
}

impl Inner {
    async fn embed(&self, inputs: &[Content], options: &EmbeddingOptions) -> Result<Embeddings> {
        if inputs.is_empty() {
            return Ok(Embeddings::default().with_options(options.clone()));
        }
        let own = options.model.as_deref().filter(|model| !model.is_empty());
        let model = own.unwrap_or(&self.model);
        let mut request = self
            .connection
            .request("v1/embeddings", &body(model, inputs, options)?)?;
        request.call.model = Some(model.into());
        let answer = self.connection.send(request, FAILURE).await?;
        let answer = answer.body.read(LONGEST_BODY).await;
        let answer = answer.map_err(|error| FAILURE.no_answer(error))?;
        let answer: Value = serde_json::from_slice(&answer)
            .map_err(|error| FAILURE.invalid(&error).with_source(error))?;
        if let Some(error) = FAILURE.inside(&answer) {
            return Err(error);
        }
        Ok(read(&answer, inputs.len(), model)?.with_options(options.clone()))
    }
}

fn body(model: &str, inputs: &[Content], options: &EmbeddingOptions) -> Result<JsonMap> {
    let text = |(index, input): (usize, &Content)| {
        let text = input.as_text().map(Value::from);
        text.ok_or_else(|| {
            let name = input.type_name();
            let text =
                format!("Mistral embeds only text, but the input at index {index} is '{name}'.");
            Error::new(ErrorKind::InvalidValue, text)
        })
    };
    let texts = inputs.iter().enumerate().map(text);
    let texts = texts.collect::<Result<Vec<_>>>()?;
    let mut body = JsonMap::new();
    body.insert("model".to_owned(), model.into());
    body.insert("input".to_owned(), texts.into());
    if let Some(size) = options.dimensions.filter(|size| *size > 0) {
        body.insert("output_dimension".to_owned(), size.into());
    }
    Ok(body)
}

fn read(answer: &Value, inputs: usize, asked: &str) -> Result<Embeddings> {
    let text = |name| answer.get(name).and_then(Value::as_str);
    let model = text("model").filter(|name| !name.is_empty());
    let model = model.unwrap_or(asked);
    let data = answer.get("data").and_then(Value::as_array);
    let mut data: Vec<_> = data.into_iter().flatten().collect();
    // With another number nobody knows which vector belongs to which text.
    if data.len() != inputs {
        let count = data.len();
        return Err(FAILURE.invalid(format!("{count} vectors for {inputs} inputs")));
    }
    sort(&mut data)?;
    let vector = |item: &Value| {
        let numbers = item.get("embedding").cloned().unwrap_or_default();
        let vector = Vector::from_json(numbers, &Element::Float32);
        let vector = vector.ok().flatten();
        let vector = vector.filter(|vector| vector.dimensions().is_some_and(|size| size > 0));
        let vector = vector.ok_or_else(|| FAILURE.invalid("a vector has a wrong form"))?;
        Ok(Embedding::new(vector).model(model))
    };
    let items = data.into_iter().map(vector).collect::<Result<Vec<_>>>()?;
    let count = |name: &str| answer.get("usage")?.get(name)?.as_i64();
    let counts = [
        (UsageDetails::INPUT, count("prompt_tokens")),
        (UsageDetails::TOTAL, count("total_tokens")),
    ];
    let counts = counts
        .into_iter()
        .filter_map(|(name, count)| Some((name, count?)));
    let counts: Vec<_> = counts.collect();
    let all = Embeddings::new(items);
    Ok(if counts.is_empty() {
        all
    } else {
        all.with_usage(counts.into_iter().collect())
    })
}

/// Puts the vectors in the order of the texts. A service that leaves out all numbers sends them in this order already.
fn sort(data: &mut [&Value]) -> Result<()> {
    let has_none = |item: &&Value| item.get("index").is_none_or(Value::is_null);
    if data.iter().all(has_none) {
        return Ok(());
    }
    let index = |item: &&Value| item.get("index").and_then(Value::as_u64);
    data.sort_by_key(index);
    // Nobody would see that a vector belongs to another text.
    if data.iter().map(index).eq((0..).map(Some).take(data.len())) {
        Ok(())
    } else {
        Err(FAILURE.invalid("it has not one vector for each input"))
    }
}

impl EmbeddingClient for MistralEmbeddingClient {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        Box::pin(self.0.embed(inputs, options))
    }

    fn info(&self) -> EmbeddingClientInfo {
        EmbeddingClientInfo::new(PROVIDER)
            .url(self.service_url())
            .default_model(self.model())
    }
}

impl fmt::Debug for MistralEmbeddingClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MistralEmbeddingClient")
            .field("model", &self.0.model)
            .field("service_url", &ShownUri(&self.0.connection.service_url))
            .finish_non_exhaustive()
    }
}
