//! Searches one index before each run.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::embedding::{EmbeddingClient, EmbeddingOptions};
use agent_framework_core::telemetry::{features, log_text, mark_feature_used};
use agent_framework_core::{BoxFuture, ContextProvider, Turn, share};
use agent_framework_types::{Content, Error, ErrorKind, JsonMap, Message, Result};
use futures_util::lock::Mutex;
use serde_json::{Value, json};
use tracing::warn;

use super::index::{VectorField, choose};
use super::{Frame, check, is_talk, text_of, wrong};
use crate::connection::{SearchConnection, path};
use crate::field::Number;
use crate::{AzureSearchSettings, documents};

/// The ranker of the service looks at so many documents.
const RANKED: usize = 50;
/// Fields that often have the text of a document, the best one first.
const TEXTS: [&str; 5] = ["content", "text", "description", "body", "chunk"];

/// Searches one index with the messages of a run, and gives the model the documents.
///
/// It searches for the words, and for the meaning when the index has a vector field: one that the service fills itself, or one for the
/// vectors of an [embedder](AzureSearchContextBuilder::embedder). It finds the field itself when there is only one that fits.
///
/// A connection [for a person](SearchConnection::for_person) finds only what this person may see. Then make a provider for each person.
///
/// ```
/// use agent_framework_azure_ai_search::{AzureSearchContext, SearchConnection};
///
/// # fn run(connection: SearchConnection) -> agent_framework_types::Result<()> {
/// let hotels = AzureSearchContext::builder(connection).index_name("hotels").top(3).build()?;
/// # Ok(())
/// # }
/// ```
///
/// Whoever writes documents into the index can also write to the model. Do not give it more rights for this run than such a person has.
#[derive(Clone)]
pub struct AzureSearchContext(Arc<Inner>);

struct Inner {
    frame: Frame,
    connection: SearchConnection,
    index: String,
    top: usize,
    semantic_configuration: Option<String>,
    embedder: Option<Arc<dyn EmbeddingClient>>,
    /// The vector field, when it is known.
    field: Mutex<Option<VectorField>>,
}

impl fmt::Debug for AzureSearchContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AzureSearchContext")
            .field("id", &self.0.frame.id)
            .field("index", &self.0.index)
            .field("connection", &self.0.connection)
            .finish_non_exhaustive()
    }
}

/// The settings of an [`AzureSearchContext`].
#[must_use]
pub struct AzureSearchContextBuilder {
    frame: Frame,
    connection: SearchConnection,
    settings: AzureSearchSettings,
    index: Option<String>,
    top: usize,
    semantic_configuration: Option<String>,
    vector_field: Option<String>,
    embedder: Option<Arc<dyn EmbeddingClient>>,
}

impl AzureSearchContext {
    /// A provider over this connection. It needs at least the name of an index.
    pub fn builder(connection: SearchConnection) -> AzureSearchContextBuilder {
        AzureSearchContextBuilder {
            frame: Frame::default(),
            connection,
            settings: AzureSearchSettings::new(),
            index: None,
            top: 5,
            semantic_configuration: None,
            vector_field: None,
            embedder: None,
        }
    }

    /// The index that it searches.
    #[must_use]
    pub fn index_name(&self) -> &str {
        &self.0.index
    }

    /// The vector field. Runs that come at the same time ask only once.
    async fn field(&self) -> VectorField {
        let mut known = self.0.field.lock().await;
        if let Some(field) = &*known {
            return field.clone();
        }
        let has_embedder = self.0.embedder.is_some();
        let field = match self.0.connection.read(path("indexes", &self.0.index)).await {
            Ok(Some(index)) => choose(index, has_embedder),
            Ok(None) => {
                warn!("The search index has no definition. The search uses words only.");
                VectorField::None
            }
            Err(error) => {
                warn!(error = %log_text(&error), "The definition of the search index cannot be read. The search uses words only.");
                // A key that only reads documents never gets the definition. After any other error the next run asks again.
                if matches!(error.status(), Some(400..=407)) {
                    *known = Some(VectorField::None);
                }
                return VectorField::None;
            }
        };
        *known = Some(field.clone());
        field
    }

    /// The part of the request about the vector.
    async fn vector_query(&self, question: &str) -> Result<Option<Value>> {
        let neighbors = match self.0.semantic_configuration {
            Some(_) => self.0.top.max(RANKED),
            None => self.0.top,
        };
        match (self.field().await, &self.0.embedder) {
            (VectorField::ByService(field), _) => Ok(Some(
                json!({ "kind": "text", "text": question, "k": neighbors, "fields": field }),
            )),
            (VectorField::ByClient(field), Some(embedder)) => {
                let options = EmbeddingOptions::default();
                let vectors = embedder.embed(&[Content::text(question)], &options).await?;
                let Some(first) = vectors.items.into_iter().next() else {
                    return Err(Error::new(
                        ErrorKind::IntegrationInvalidResponse,
                        "The embedder gave no vector for the question.",
                    ));
                };
                let vector = Number::Single.range().encode(&first.vector, crate::STORE)?;
                Ok(Some(
                    json!({ "kind": "vector", "vector": vector, "k": neighbors, "fields": field }),
                ))
            }
            _ => Ok(None),
        }
    }

    async fn find(&self, question: &str) -> Result<Vec<Message>> {
        let mut body = JsonMap::from_iter([
            ("search".to_owned(), json!(question)),
            ("top".to_owned(), json!(self.0.top)),
        ]);
        if let Some(query) = self.vector_query(question).await? {
            body.insert("vectorQueries".to_owned(), json!([query]));
        }
        if let Some(name) = &self.0.semantic_configuration {
            body.insert("queryType".to_owned(), json!("semantic"));
            body.insert("semanticConfiguration".to_owned(), json!(name));
            body.insert("captions".to_owned(), json!("extractive"));
        }
        let index = path("indexes", &self.0.index);
        let found = documents::search(&self.0.connection, &index, body, self.0.top).await?;
        Ok(found
            .iter()
            .filter_map(text_of_document)
            .map(Message::user)
            .collect())
    }
}

/// The text of a document with its source. `None` when it has none.
fn text_of_document(document: &JsonMap) -> Option<String> {
    let text = |name: &str| match document.get(name)? {
        Value::String(text) => (!text.is_empty()).then(|| text.clone()),
        Value::Array(list) if list.is_empty() => None,
        Value::Object(map) if map.is_empty() => None,
        Value::Null | Value::Bool(false) => None,
        other => Some(other.to_string()),
    };
    let all = || {
        let part = |(name, value): (&String, &Value)| {
            let text = value.as_str().filter(|text| !text.is_empty())?;
            let is_hidden = name.starts_with('@') || name == "id";
            (!is_hidden).then(|| format!("{name}: {text}"))
        };
        let parts: Vec<_> = document.iter().filter_map(part).collect();
        (!parts.is_empty()).then(|| parts.join(" | "))
    };
    let found = TEXTS.into_iter().find_map(text).or_else(all)?;
    Some(match text("id").or_else(|| text("@search.id")) {
        Some(id) => format!("[Source: {id}] {found}"),
        None => found,
    })
}

impl ContextProvider for AzureSearchContext {
    fn id(&self) -> &str {
        &self.0.frame.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            mark_feature_used(features::AZURE_AI_SEARCH);
            let talk = turn.input.iter().filter(|message| is_talk(message));
            let question: Vec<_> = talk.filter_map(text_of).collect();
            if question.is_empty() {
                return Ok(());
            }
            let found = self.find(&question.join("\n")).await?;
            self.0.frame.add(turn, found);
            Ok(())
        })
    }
}

impl AzureSearchContextBuilder {
    /// Sets the index. It wins over the one in the settings.
    pub fn index_name(mut self, name: impl Into<String>) -> Self {
        self.index = Some(name.into());
        self
    }

    /// Takes the index from here when no name is set.
    pub fn settings(mut self, settings: AzureSearchSettings) -> Self {
        self.settings = settings;
        self
    }

    /// Sets the id of the provider. Without it: `azure_ai_search`.
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.frame.id = id.into();
        self
    }

    /// Sets the text before the documents.
    pub fn prompt(mut self, text: impl Into<String>) -> Self {
        self.frame.prompt = text.into();
        self
    }

    /// Sets the most documents of one search. Without it: 5.
    pub fn top(mut self, count: usize) -> Self {
        self.top = count;
        self
    }

    /// Lets the service rank the documents by their meaning, with this configuration of the index.
    pub fn semantic_configuration(mut self, name: impl Into<String>) -> Self {
        self.semantic_configuration = Some(name.into());
        self
    }

    /// Sets the field for the vectors of the [embedder](Self::embedder). Then the provider does not read the definition of the index.
    pub fn vector_field(mut self, name: impl Into<String>) -> Self {
        self.vector_field = Some(name.into());
        self
    }

    /// Sets the client that turns the question into a vector. It must be the same model that made the vectors of the documents.
    pub fn embedder(mut self, client: impl EmbeddingClient + 'static) -> Self {
        self.embedder = Some(share(client, |it| it));
        self
    }

    /// Makes the provider. It makes no request.
    ///
    /// # Errors
    ///
    /// There is no index, a name cannot be used, the number of documents is 0, or a vector field has no embedder.
    pub fn build(self) -> Result<AzureSearchContext> {
        let Some(index) = self.index.or(self.settings.index_name) else {
            return Err(Error::new(
                ErrorKind::SettingNotFound,
                "The context provider needs an index_name: set it, or set AZURE_SEARCH_INDEX_NAME.",
            ));
        };
        let index = check("index_name", index)?;
        if self.top == 0 {
            return wrong("The number of documents must be greater than 0.");
        }
        if self.vector_field.is_some() && self.embedder.is_none() {
            return wrong(
                "A vector_field needs an embedder that makes the vector of the question.",
            );
        }
        Ok(AzureSearchContext(Arc::new(Inner {
            frame: self.frame,
            connection: self.connection,
            index,
            top: self.top,
            semantic_configuration: self.semantic_configuration,
            embedder: self.embedder,
            field: Mutex::new(self.vector_field.map(VectorField::ByClient)),
        })))
    }
}
