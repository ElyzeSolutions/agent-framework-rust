//! An embedding client and a store that write down what they get.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use agent_framework_core::{BoxFuture, Tool, ToolContext, ToolError};
use agent_framework_types::{Content, Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::embedding::{EmbeddingClient, EmbeddingOptions, Embeddings};
use agent_framework_vectors::store::{
    Capabilities, ListRequest, RawCollection, RawSearch, StoredRecord, VectorStore,
};
use agent_framework_vectors::{
    Collection, Definition, Element, Field, FieldType, IndexKind, Key, Metric, SearchMode,
    SearchResult, SearchResults, Vector,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub text: String,
    /// A vector, or a text to make a vector of.
    #[serde(default)]
    pub vector: Option<Vector>,
    /// It is not in the definition, so the store never gets it.
    #[serde(default = "general")]
    pub category: String,
}

fn general() -> String {
    "general".to_owned()
}

impl Record {
    pub fn new(id: &str, text: &str) -> Self {
        Self {
            id: id.to_owned(),
            text: text.to_owned(),
            vector: None,
            category: general(),
        }
    }

    pub fn to_embed(id: &str, text: &str, source: &str) -> Self {
        Self {
            vector: Some(Vector::source(source)),
            ..Self::new(id, text)
        }
    }

    pub fn with_vector(id: &str, text: &str, vector: &[f32]) -> Self {
        Self {
            vector: Some(vector.into()),
            ..Self::new(id, text)
        }
    }
}

pub fn definition() -> Definition {
    let fields = [
        Field::key("id", FieldType::Text).stored_as("record_id"),
        Field::data("text", FieldType::Text)
            .stored_as("body")
            .full_text_indexed(),
        Field::vector("vector", 2)
            .index(IndexKind::Hnsw)
            .metric(Metric::CosineSimilarity)
            .provider_option("index", json!({"ef_construction": 200})),
    ];
    Definition::new(fields).unwrap().named("records")
}

type Call = (Vec<Content>, EmbeddingOptions);
type Answer = dyn Fn(&[Content]) -> Result<Embeddings> + Send + Sync;

/// Its vector is the length of the text, and 0.5.
#[derive(Clone)]
pub struct FakeEmbedder {
    calls: Arc<Mutex<Vec<Call>>>,
    answer: Arc<Answer>,
}

impl FakeEmbedder {
    pub fn new() -> Self {
        Self::with(|inputs| {
            #[expect(clippy::cast_precision_loss, reason = "the texts are short")]
            let vector = |input: &Content| [input.as_text().unwrap().len() as f32, 0.5];
            Ok(inputs.iter().map(vector).collect())
        })
    }

    pub fn with(answer: impl Fn(&[Content]) -> Result<Embeddings> + Send + Sync + 'static) -> Self {
        Self {
            calls: Arc::default(),
            answer: Arc::new(answer),
        }
    }

    pub fn failing(text: &'static str) -> Self {
        Self::with(move |_| Err(Error::new(ErrorKind::Other, text)))
    }

    /// The texts of the last call.
    pub fn texts(&self) -> Vec<String> {
        let calls = self.calls.lock().unwrap();
        let Some((inputs, _)) = calls.last() else {
            return Vec::new();
        };
        let texts = inputs
            .iter()
            .map(|input| input.as_text().unwrap().to_owned());
        texts.collect()
    }

    pub fn options(&self) -> EmbeddingOptions {
        self.calls.lock().unwrap().last().unwrap().1.clone()
    }

    pub fn call_count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}

impl EmbeddingClient for FakeEmbedder {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        options: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        let call = (inputs.to_vec(), options.clone());
        self.calls.lock().unwrap().push(call);
        Box::pin(std::future::ready((self.answer)(inputs)))
    }
}

/// What the store got, and what it must answer.
#[derive(Default)]
pub struct Seen {
    pub created: bool,
    pub records: Vec<StoredRecord>,
    pub upserts: usize,
    pub lists: Vec<ListRequest>,
    pub searches: Vec<RawSearch>,
    /// The next operation fails with this error.
    pub errors: VecDeque<Error>,
    pub upsert_keys: Option<Vec<Key>>,
    pub results: Option<Vec<Result<SearchResult<StoredRecord>>>>,
}

#[derive(Clone)]
pub struct FakeStore {
    definition: Arc<Definition>,
    capabilities: Capabilities,
    seen: Arc<Mutex<Seen>>,
}

impl FakeStore {
    pub fn new() -> Self {
        Self::of(definition())
    }

    pub fn of(definition: Definition) -> Self {
        let capabilities = Capabilities::new("FakeStore")
            .search_modes([SearchMode::Vector, SearchMode::KeywordHybrid])
            .key_types([FieldType::Text])
            .elements([Element::Float32]);
        Self {
            definition: Arc::new(definition),
            capabilities,
            seen: Arc::default(),
        }
    }

    pub fn only_vector_search(mut self) -> Self {
        self.capabilities = self.capabilities.search_modes([SearchMode::Vector]);
        self
    }

    pub fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap()
    }

    pub fn last_search(&self) -> RawSearch {
        self.seen().searches.last().unwrap().clone()
    }

    pub fn fail(&self, kind: ErrorKind, text: &str) {
        self.seen().errors.push_back(Error::new(kind, text));
    }

    /// Puts a record in without the framework.
    pub fn put(&self, id: &str, body: &str) {
        self.seen().records.push(stored(id, body));
    }

    pub fn open<T: agent_framework_vectors::Record>(&self) -> Collection<T> {
        Collection::new(Arc::new(self.clone()))
    }

    pub fn records(&self) -> Collection<Record> {
        self.open()
    }

    pub fn stored(&self, id: &str) -> StoredRecord {
        let seen = self.seen();
        let mut records = seen.records.iter();
        let found = records.find(|record| record.values["record_id"] == id);
        found.unwrap().clone()
    }

    fn next_error(&self) -> Result<()> {
        self.seen().errors.pop_front().map_or(Ok(()), Err)
    }
}

pub fn stored(id: &str, body: &str) -> StoredRecord {
    let values = object(json!({"record_id": id, "body": body}));
    let vectors = [("vector".to_owned(), Vector::from([1.0_f32, 0.0]))];
    StoredRecord {
        values,
        vectors: vectors.into(),
    }
}

impl VectorStore for FakeStore {
    fn collection(&self, name: &str, _: Arc<Definition>) -> Result<Arc<dyn RawCollection>> {
        assert_eq!(name, "records");
        Ok(Arc::new(self.clone()))
    }

    fn list_collections<'a>(&'a self, _: &'a JsonMap) -> BoxFuture<'a, Result<Vec<String>>> {
        let names = self.seen().created.then(|| "records".to_owned());
        Box::pin(std::future::ready(Ok(names.into_iter().collect())))
    }

    fn delete_collection<'a>(
        &'a self,
        name: &'a str,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>> {
        if name == "records" {
            return self.ensure_deleted(options);
        }
        Box::pin(std::future::ready(Ok(())))
    }
}

impl RawCollection for FakeStore {
    fn name(&self) -> &str {
        self.definition.collection_name().unwrap_or("records")
    }

    fn definition(&self) -> &Arc<Definition> {
        &self.definition
    }

    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    fn exists<'a>(&'a self, _: &'a JsonMap) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move { Ok(self.seen().created) })
    }

    fn ensure_exists<'a>(&'a self, _: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            self.seen().created = true;
            Ok(())
        })
    }

    fn ensure_deleted<'a>(&'a self, _: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let mut seen = self.seen();
            seen.created = false;
            seen.records.clear();
            Ok(())
        })
    }

    fn upsert<'a>(
        &'a self,
        records: Vec<StoredRecord>,
        _: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<Key>>> {
        Box::pin(async move {
            self.next_error()?;
            let mut seen = self.seen();
            seen.upserts += 1;
            let mut keys = Vec::new();
            for record in records {
                let key = record.key(&self.definition)?.unwrap();
                seen.records
                    .retain(|old| old.key(&self.definition).unwrap().as_ref() != Some(&key));
                seen.records.push(record);
                keys.push(key);
            }
            Ok(seen.upsert_keys.clone().unwrap_or(keys))
        })
    }

    fn get<'a>(
        &'a self,
        keys: &'a [Key],
        _: bool,
        _: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>> {
        Box::pin(async move {
            self.next_error()?;
            let seen = self.seen();
            let find = |key: &Key| {
                let mut records = seen.records.iter();
                let is_it = |record: &&StoredRecord| {
                    record.key(&self.definition).unwrap().as_ref() == Some(key)
                };
                records.find(is_it).cloned()
            };
            Ok(keys.iter().filter_map(find).collect())
        })
    }

    fn list<'a>(
        &'a self,
        request: ListRequest,
        _: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>> {
        Box::pin(async move {
            self.next_error()?;
            let mut seen = self.seen();
            let page = seen.records.iter().skip(request.skip).take(request.top);
            let page = page.cloned().collect();
            seen.lists.push(request);
            Ok(page)
        })
    }

    fn delete<'a>(&'a self, keys: &'a [Key], _: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            self.next_error()?;
            let is_kept = |record: &StoredRecord| {
                !keys.contains(&record.key(&self.definition).unwrap().unwrap())
            };
            self.seen().records.retain(is_kept);
            Ok(())
        })
    }

    fn search<'a>(
        &'a self,
        request: RawSearch,
        _: &'a JsonMap,
    ) -> BoxFuture<'a, Result<SearchResults<StoredRecord>>> {
        Box::pin(async move {
            self.next_error()?;
            let mut seen = self.seen();
            seen.searches.push(request);
            let count = seen.records.len();
            let results = seen.results.take().unwrap_or_else(|| {
                let scored = seen.records.iter().zip([0.9, 0.4]);
                let scored = scored.map(|(record, score)| SearchResult::new(record.clone(), score));
                scored.map(Ok).collect()
            });
            let results = SearchResults::from_stream(futures_util::stream::iter(results));
            Ok(results.with_metadata(object(json!({"mock_count": count}))))
        })
    }
}

pub fn object(value: Value) -> JsonMap {
    match value {
        Value::Object(map) => map,
        other => panic!("{other} is not an object"),
    }
}

/// Runs a tool like a model does. The answer is the JSON or the text of the first content.
pub async fn call(tool: &Tool, arguments: Value) -> Result<Value, ToolError> {
    let contents = tool
        .invoke(object(arguments), ToolContext::default())
        .await?;
    let text = contents[0].as_text().unwrap();
    Ok(serde_json::from_str(text).unwrap_or_else(|_| json!(text)))
}

/// The error of a tool as `(argument, text)`. The argument is empty when the tool ran and failed.
pub async fn call_error(tool: &Tool, arguments: Value) -> (String, String) {
    match tool.invoke(object(arguments), ToolContext::default()).await {
        Err(ToolError::InvalidArguments(error)) => {
            let text = format!("{error} {}", error.detail);
            (error.path, text)
        }
        Err(ToolError::Failed(error)) => (String::new(), format!("{:?}: {error}", error.kind())),
        other => panic!("the tool must fail, but it gives {other:?}"),
    }
}

/// The error must have this kind and this part of the text.
#[track_caller]
pub fn assert_error<T>(result: Result<T>, kind: ErrorKind, part: &str) {
    let Err(error) = result else {
        panic!("there must be an error with '{part}'");
    };
    let text = error.message();
    assert!(text.contains(part), "'{text}' must contain '{part}'");
    assert_eq!(error.kind(), kind, "{text}");
}

pub fn texts<const N: usize>(texts: [&str; N]) -> [Content; N] {
    texts.map(Content::text)
}
