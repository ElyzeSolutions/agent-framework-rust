//! What a program can say about a knowledge base.

use agent_framework_core::Secret;
use agent_framework_types::JsonMap;
use serde_json::{Value, json};

/// How much the service thinks about a question before it searches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum RetrievalEffort {
    /// It searches with the text as it is.
    #[default]
    Minimal,
    /// A model plans the searches, from the last messages with their pictures. It needs a preview version.
    Low,
    /// The same, with more searches. It needs a preview version.
    Medium,
}

impl RetrievalEffort {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
        }
    }
}

/// What the service gives.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum KnowledgeOutput {
    /// The parts of the documents that fit.
    #[default]
    ExtractiveData,
    /// An answer that a model of the service wrote from them. It needs a preview version.
    AnswerSynthesis,
}

impl KnowledgeOutput {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::ExtractiveData => "extractiveData",
            Self::AnswerSynthesis => "answerSynthesis",
        }
    }
}

/// The model of Azure OpenAI that a new knowledge base uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeModel {
    pub(super) resource_url: String,
    pub(super) deployment: String,
    pub(super) api_key: Option<Secret>,
}

impl KnowledgeModel {
    /// The model behind this deployment. Without a key the search service signs in with its own identity.
    pub fn new(resource_url: impl Into<String>, deployment: impl Into<String>) -> Self {
        Self {
            resource_url: resource_url.into(),
            deployment: deployment.into(),
            api_key: None,
        }
    }

    /// Sets the key. The search service keeps it.
    #[must_use]
    pub fn api_key(mut self, key: impl Into<Secret>) -> Self {
        self.api_key = Some(key.into());
        self
    }

    pub(super) fn to_json(&self) -> Value {
        let mut parameters = json!({
            "resourceUri": self.resource_url,
            "deploymentId": self.deployment,
            "modelName": self.deployment,
        });
        if let (Some(key), Value::Object(parameters)) = (&self.api_key, &mut parameters) {
            parameters.insert("apiKey".to_owned(), json!(key.expose()));
        }
        json!({ "kind": "azureOpenAI", "azureOpenAIParameters": parameters })
    }
}

/// How one source of a knowledge base is searched.
///
/// ```
/// use agent_framework_azure_ai_search::KnowledgeSource;
///
/// let source = KnowledgeSource::new("docs-source", "searchIndex").with("filterAddOn", "category eq 'docs'");
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct KnowledgeSource {
    pub(super) name: String,
    options: JsonMap,
}

impl KnowledgeSource {
    /// The source with this name. The kind must be the one of the source, for example `searchIndex` or `web`.
    pub fn new(name: impl Into<String>, kind: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            options: JsonMap::from_iter([("kind".to_owned(), Value::String(kind.into()))]),
        }
    }

    /// Sets an option with the name that it has in the REST interface.
    ///
    /// The service gets the value as it is. Never build a filter such as `filterAddOn` from a text that a person or a model wrote.
    #[must_use]
    pub fn with(mut self, option: impl Into<String>, value: impl Into<Value>) -> Self {
        self.options.insert(option.into(), value.into());
        self
    }

    /// Says if the citations have the fields of their documents. Without it they have them.
    #[must_use]
    pub fn include_source_data(self, include: bool) -> Self {
        self.with("includeReferenceSourceData", include)
    }

    pub(super) fn to_json(&self) -> Value {
        let mut json = self.options.clone();
        json.insert("knowledgeSourceName".to_owned(), json!(self.name));
        json.entry("includeReferenceSourceData")
            .or_insert(Value::Bool(true));
        Value::Object(json)
    }
}
