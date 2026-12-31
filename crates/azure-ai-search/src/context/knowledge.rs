//! Asks a knowledge base before each run.

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::{BoxFuture, ContextProvider, Turn, exactly_one};
use agent_framework_types::{Content, Message, Result};
use agent_framework_vectors::store::http::Call;
use futures_util::lock::Mutex;
use http::Method;
use serde_json::{Value, json};

use super::answer::messages;
use super::options::{KnowledgeModel, KnowledgeOutput, KnowledgeSource, RetrievalEffort};
use super::{Frame, check, is_talk, text_of, wrong};
use crate::AzureSearchSettings;
use crate::connection::{SearchConnection, check_name, invalid, path};
use crate::version::Preview;

/// Asks a knowledge base with the last messages of a run, and gives the model what it finds, with citations.
///
/// The service plans the search over all sources of the knowledge base. Use one that is there, or let the provider make one from an index
/// at the first run: `<index>-kb` with the source `<index>-source`. It then sets the definition of this knowledge base in each process
/// again.
///
/// A connection [for a person](SearchConnection::for_person) finds only what this person may see. Then make a provider for each person.
///
/// ```
/// use agent_framework_azure_ai_search::{KnowledgeBaseContext, SearchConnection};
///
/// # fn run(connection: SearchConnection) -> agent_framework_types::Result<()> {
/// let handbook = KnowledgeBaseContext::builder(connection).knowledge_base_name("handbook").build()?;
/// # Ok(())
/// # }
/// ```
///
/// Whoever writes documents into a source can also write to the model. Do not give it more rights for this run than such a person has.
#[derive(Clone)]
pub struct KnowledgeBaseContext(Arc<Inner>);

struct Inner {
    frame: Frame,
    connection: SearchConnection,
    name: String,
    /// What a new knowledge base needs. `None`: it is there.
    new: Option<NewBase>,
    effort: RetrievalEffort,
    output: KnowledgeOutput,
    sources: Vec<KnowledgeSource>,
    history: usize,
    /// The options of all sources, when the knowledge base is ready.
    ready: Mutex<Option<Arc<Vec<Value>>>>,
}

struct NewBase {
    index: String,
    source: String,
    model: KnowledgeModel,
}

impl fmt::Debug for KnowledgeBaseContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KnowledgeBaseContext")
            .field("id", &self.0.frame.id)
            .field("knowledge_base", &self.0.name)
            .field("connection", &self.0.connection)
            .finish_non_exhaustive()
    }
}

/// The settings of a [`KnowledgeBaseContext`].
#[must_use]
pub struct KnowledgeBaseContextBuilder {
    frame: Frame,
    connection: SearchConnection,
    settings: AzureSearchSettings,
    knowledge_base: Option<String>,
    index: Option<String>,
    model: Option<KnowledgeModel>,
    effort: RetrievalEffort,
    output: KnowledgeOutput,
    sources: Vec<KnowledgeSource>,
    history: usize,
}

/// True for a picture with an address that the service can read.
fn is_image(content: &Content) -> bool {
    content
        .as_media()
        .is_some_and(|media| !media.uri.is_empty())
        && content.has_top_level_media_type("image").unwrap_or(false)
}

/// A message for the service: its texts and pictures. `None` when it has none.
fn question(message: &Message) -> Option<Value> {
    let item = |content: &Content| {
        if let Some(text) = content.as_text() {
            return (!text.trim().is_empty()).then(|| json!({ "type": "text", "text": text }));
        }
        let media = content.as_media().filter(|_| is_image(content))?;
        Some(json!({ "type": "image", "image": { "url": media.uri } }))
    };
    let items: Vec<_> = message.contents.iter().filter_map(item).collect();
    (!items.is_empty()).then(|| json!({ "role": message.role, "content": items }))
}

impl KnowledgeBaseContext {
    /// A provider over this connection. It needs at least the name of a knowledge base, or of an index with a model.
    pub fn builder(connection: SearchConnection) -> KnowledgeBaseContextBuilder {
        KnowledgeBaseContextBuilder {
            frame: Frame::default(),
            connection,
            settings: AzureSearchSettings::new(),
            knowledge_base: None,
            index: None,
            model: None,
            effort: RetrievalEffort::default(),
            output: KnowledgeOutput::default(),
            sources: Vec::new(),
            history: 10,
        }
    }

    /// The knowledge base that it asks.
    #[must_use]
    pub fn knowledge_base_name(&self) -> &str {
        &self.0.name
    }

    /// Replaces what is known of the sources with what the program says. A source that is not known comes last.
    fn with_own(&self, known: Vec<KnowledgeSource>) -> Vec<Value> {
        let own = &self.0.sources;
        let names: HashSet<_> = known.iter().map(|source| source.name.clone()).collect();
        let find = |known: KnowledgeSource| {
            let own = own.iter().find(|own| own.name == known.name);
            own.map_or_else(|| known.to_json(), KnowledgeSource::to_json)
        };
        let known = known.into_iter().map(find);
        let more = own.iter().filter(|own| !names.contains(&own.name));
        known.chain(more.map(KnowledgeSource::to_json)).collect()
    }

    /// The sources of a knowledge base that is there. Their options need their kind, and only the source itself knows it.
    async fn read_sources(&self) -> Result<Vec<KnowledgeSource>> {
        let connection = &self.0.connection;
        let call = Call::new(Method::GET, path("knowledgebases", &self.0.name));
        let base = connection.send(call).await?.body;
        let mut sources = Vec::new();
        let named = base.get("knowledgeSources").and_then(Value::as_array);
        for source in named.into_iter().flatten() {
            let name = source.get("name").and_then(Value::as_str);
            let name = name.filter(|name| check_name(name).is_ok());
            let name = name.ok_or_else(|| invalid("has a knowledge source without a good name"))?;
            let call = Call::new(Method::GET, path("knowledgesources", name));
            let source = connection.send(call).await?.body;
            let kind = source.get("kind").and_then(Value::as_str);
            let kind = kind.ok_or_else(|| invalid("has a knowledge source without a kind"))?;
            sources.push(KnowledgeSource::new(name, kind));
        }
        Ok(sources)
    }

    async fn create(&self, new: &NewBase) -> Result<()> {
        let connection = &self.0.connection;
        let NewBase { index, source, .. } = new;
        let there = connection.read(path("knowledgesources", source)).await?;
        if there.is_none() {
            let call = Call::new(Method::POST, "knowledgesources").body(json!({
                "name": source,
                "description": format!("Knowledge source for {index} search index"),
                "kind": "searchIndex",
                "searchIndexParameters": { "searchIndexName": index },
            }));
            match connection.send(call).await {
                // Another program made it in this moment.
                Err(error) if error.status() == Some(409) => {}
                Err(error) => return Err(error.into()),
                Ok(_) => {}
            }
        }
        let mut base = json!({
            "name": self.0.name,
            "description": format!("Knowledge Base for multi-hop retrieval across {index}"),
            "knowledgeSources": [{ "name": source }],
            "models": [new.model.to_json()],
        });
        self.add_preview(&mut base);
        connection
            .put(path("knowledgebases", &self.0.name), base)
            .await?;
        Ok(())
    }

    /// Adds what only a preview version can read. A stable version always works with the defaults.
    fn add_preview(&self, body: &mut Value) {
        let version = self.0.connection.version();
        let Value::Object(body) = body else { return };
        if version.has(Preview::AnswerSynthesis) {
            body.insert("outputMode".to_owned(), json!(self.0.output.name()));
        }
        if version.has(Preview::RetrievalEffort) {
            body.insert(
                "retrievalReasoningEffort".to_owned(),
                json!({ "kind": self.0.effort.name() }),
            );
        }
    }

    /// Makes the knowledge base ready once, and gives the options of its sources. Runs that come at the same time wait for the first one.
    /// After an error the next run tries again.
    async fn ready(&self) -> Result<Arc<Vec<Value>>> {
        let mut ready = self.0.ready.lock().await;
        if let Some(sources) = &*ready {
            return Ok(Arc::clone(sources));
        }
        let known = if let Some(new) = &self.0.new {
            self.create(new).await?;
            vec![KnowledgeSource::new(new.source.as_str(), "searchIndex")]
        } else {
            self.read_sources().await?
        };
        let sources = Arc::new(self.with_own(known));
        *ready = Some(Arc::clone(&sources));
        Ok(sources)
    }

    async fn ask(&self, talk: &[&Message]) -> Result<Vec<Message>> {
        let name = format!("{}/retrieve", path("knowledgebases", &self.0.name));
        // The token of the person first: without it nothing may happen.
        let call = Call::new(Method::POST, name);
        let call = self.0.connection.identify(call).await?;
        let sources = self.ready().await?;
        let mut body = if self.0.effort == RetrievalEffort::Minimal {
            let texts: Vec<_> = talk.iter().filter_map(|message| text_of(message)).collect();
            json!({ "intents": [{ "type": "semantic", "search": texts.join("\n") }] })
        } else {
            let talk: Vec<_> = talk
                .iter()
                .filter_map(|message| question(message))
                .collect();
            json!({ "messages": talk })
        };
        self.add_preview(&mut body);
        if let Value::Object(body) = &mut body {
            body.insert("includeActivity".to_owned(), json!(true));
            if !sources.is_empty() {
                body.insert("knowledgeSourceParams".to_owned(), json!(*sources));
            }
        }
        messages(self.0.connection.send(call.body(body)).await?.body)
    }
}

impl ContextProvider for KnowledgeBaseContext {
    fn id(&self) -> &str {
        &self.0.frame.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            mark_feature_used(features::AZURE_AI_SEARCH);
            let sees_images = self.0.effort != RetrievalEffort::Minimal;
            let is_question = |message: &&Message| {
                is_talk(message)
                    && (text_of(message).is_some()
                        || sees_images && message.contents.iter().any(is_image))
            };
            let talk: Vec<_> = turn.input.iter().filter(is_question).collect();
            let start = talk.len().saturating_sub(self.0.history);
            let last = talk.get(start..).unwrap_or_default();
            if last.is_empty() {
                return Ok(());
            }
            let found = self.ask(last).await?;
            self.0.frame.add(turn, found);
            Ok(())
        })
    }
}

impl KnowledgeBaseContextBuilder {
    /// Uses a knowledge base that is there.
    pub fn knowledge_base_name(mut self, name: impl Into<String>) -> Self {
        self.knowledge_base = Some(name.into());
        self
    }

    /// Makes a knowledge base from this index. It needs a [model](Self::model).
    pub fn index_name(mut self, name: impl Into<String>) -> Self {
        self.index = Some(name.into());
        self
    }

    /// Sets the model of a new knowledge base.
    pub fn model(mut self, model: KnowledgeModel) -> Self {
        self.model = Some(model);
        self
    }

    /// Takes the knowledge base or the index from here when none is set. The settings must have only one of them.
    pub fn settings(mut self, settings: AzureSearchSettings) -> Self {
        self.settings = settings;
        self
    }

    /// Sets the id of the provider. Without it: `azure_ai_search`. Two providers of one agent need two ids.
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.frame.id = id.into();
        self
    }

    /// Sets the text before what was found.
    pub fn prompt(mut self, text: impl Into<String>) -> Self {
        self.frame.prompt = text.into();
        self
    }

    /// Sets how much the service thinks. Without it: [`RetrievalEffort::Minimal`].
    pub fn effort(mut self, effort: RetrievalEffort) -> Self {
        self.effort = effort;
        self
    }

    /// Sets what the service gives. Without it: [`KnowledgeOutput::ExtractiveData`].
    pub fn output(mut self, output: KnowledgeOutput) -> Self {
        self.output = output;
        self
    }

    /// Sets how one source is searched. It replaces the defaults of the source with this name.
    pub fn source(mut self, source: KnowledgeSource) -> Self {
        self.sources.push(source);
        self
    }

    /// Sets how many of the last messages the service gets. Without it: 10.
    pub fn history(mut self, count: usize) -> Self {
        self.history = count;
        self
    }

    /// Makes the provider. It makes no request.
    ///
    /// # Errors
    ///
    /// There is no knowledge base and no index, or both. An index has no model. A name cannot be used, a source is there two times, the
    /// number of messages is 0, or the version of the connection does not have the effort or the output.
    pub fn build(self) -> Result<KnowledgeBaseContext> {
        let (base, index) = match (self.knowledge_base, self.index) {
            (None, None) => (self.settings.knowledge_base_name, self.settings.index_name),
            own => own,
        };
        exactly_one(&[
            ("index_name", index.is_some()),
            ("knowledge_base_name", base.is_some()),
        ])?;
        let (name, new) = match (base, index.unwrap_or_default()) {
            (Some(name), _) => (check("knowledge_base_name", name)?, None),
            (None, index) => {
                let index = check("index_name", index)?;
                let Some(model) = self.model else {
                    return wrong("A knowledge base from an index needs a model.");
                };
                if model.deployment.trim().is_empty() || model.resource_url.trim().is_empty() {
                    return wrong("The model needs a resource_url and a deployment.");
                }
                let source = check("index_name", format!("{index}-source"))?;
                let new = NewBase {
                    source,
                    model,
                    index: index.clone(),
                };
                (format!("{index}-kb"), Some(new))
            }
        };
        let mut names = HashSet::new();
        if let Some(twice) = self
            .sources
            .iter()
            .find(|own| !names.insert(own.name.as_str()))
        {
            return wrong(format!(
                "The knowledge source '{}' is there two times.",
                twice.name
            ));
        }
        if self.history == 0 {
            return wrong("The number of messages must be greater than 0.");
        }
        if self.output != KnowledgeOutput::ExtractiveData {
            self.connection.require(&[Preview::AnswerSynthesis])?;
        }
        if self.effort != RetrievalEffort::Minimal {
            self.connection.require(&[Preview::RetrievalEffort])?;
        }
        Ok(KnowledgeBaseContext(Arc::new(Inner {
            frame: self.frame,
            connection: self.connection,
            name,
            new,
            effort: self.effort,
            output: self.output,
            sources: self.sources,
            history: self.history,
            ready: Mutex::new(None),
        })))
    }
}
