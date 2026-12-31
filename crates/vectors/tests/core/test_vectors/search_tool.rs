//! Search as a tool.

use agent_framework_core::{BoxFuture, Tool, ToolContext};
use agent_framework_types::{Content, ErrorKind, Result};
use agent_framework_vectors::embedding::EmbeddingOptions;
use agent_framework_vectors::store::{Condition, SearchResult, SearchResults, Test};
use agent_framework_vectors::tools::SearchTool;
use agent_framework_vectors::{Filter, Param, ParamType, Search, SearchMode, VectorSearch};
use serde_json::json;

use crate::support::{
    FakeEmbedder, FakeStore, Record, assert_error, call, call_error, object, stored,
};

fn store_with_one() -> FakeStore {
    let store = FakeStore::new();
    store.put("one", "first");
    store
}

fn category() -> Param {
    Param::new("category", ParamType::one_of(["travel", "work"])).required()
}

fn top(maximum: usize) -> Param {
    let param = Param::new("top", ParamType::Integer);
    param.default_value(1).minimum(1).maximum(maximum)
}

fn properties(tool: &Tool) -> Vec<String> {
    let properties = tool.spec().parameters["properties"].as_object().unwrap();
    let mut names: Vec<_> = properties.keys().cloned().collect();
    names.sort_unstable();
    names
}

#[tokio::test]
async fn test_create_search_tool_returns_mapped_results() {
    let tool = SearchTool::new(store_with_one().records())
        .name("search_records")
        .needs_approval(true)
        .top(1)
        .map(|found| format!("{}:{}", found.record.id, found.score.unwrap()))
        .build()
        .unwrap();
    assert_eq!(tool.name(), "search_records");
    assert!(tool.spec().needs_approval);
    let arguments = object(json!({"query": "first"}));
    let contents = tool
        .invoke(arguments, ToolContext::default())
        .await
        .unwrap();
    assert_eq!(contents, [Content::text("one:0.9")]);
}

#[tokio::test]
async fn test_create_search_tool_forwards_embedding_options() {
    for mode in [SearchMode::Vector, SearchMode::KeywordHybrid] {
        let embedder = FakeEmbedder::new();
        let store = store_with_one();
        let options = EmbeddingOptions::new().with("task_type", "RETRIEVAL_QUERY");
        let tool = SearchTool::new(store.records().with_embedder(embedder.clone()))
            .mode(mode)
            .embedding(options.clone())
            .build()
            .unwrap();
        call(&tool, json!({"query": "find this"})).await.unwrap();
        assert_eq!(embedder.texts(), ["find this"]);
        assert_eq!(embedder.options(), options.dimensions(2));
        let request = store.last_search();
        assert_eq!(request.text(), Some("find this"));
        assert_eq!(request.vector, Some([9.0_f32, 0.5].into()));
        assert_eq!(request.mode, mode);
        assert_eq!(properties(&tool), ["query"]);
    }
}

#[tokio::test]
async fn test_create_search_tool_rejects_unusable_embedding_options() {
    let store = FakeStore::new();
    let options = EmbeddingOptions::new().with("task_type", "RETRIEVAL_QUERY");
    let tool = SearchTool::new(store.records())
        .embedding(options)
        .build()
        .unwrap();
    let (_, text) = call_error(&tool, json!({"query": "find this"})).await;
    assert!(text.contains("requires an embedding generator"), "{text}");

    let embedder = FakeEmbedder::new();
    let tool = SearchTool::new(store.records().with_embedder(embedder.clone()))
        .embedding(EmbeddingOptions::new().dimensions(3))
        .build()
        .unwrap();
    let (_, text) = call_error(&tool, json!({"query": "find this"})).await;
    assert!(
        text.contains("must match its declared dimensions"),
        "{text}"
    );
    assert_eq!(embedder.call_count(), 0);
    assert!(store.seen().searches.is_empty());
}

#[tokio::test]
async fn test_create_search_tool_supports_declared_filter_parameters() {
    let store = store_with_one();
    let skip = Param::new("skip", ParamType::Integer);
    let tool = SearchTool::new(store.records())
        .filter(Filter::eq(
            "text",
            category().description("The category to match."),
        ))
        .top(top(5))
        .skip(skip.default_value(0).minimum(0).maximum(10))
        .build()
        .unwrap();
    let arguments = json!({"query": "first", "category": "travel", "top": 1, "skip": 2});
    call(&tool, arguments).await.unwrap();

    assert_eq!(properties(&tool), ["category", "query", "skip", "top"]);
    let schema = &tool.spec().parameters;
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(
        schema["properties"]["category"]["enum"],
        json!(["travel", "work"])
    );
    assert_eq!(schema["properties"]["top"]["minimum"], 1);
    assert_eq!(schema["properties"]["top"]["maximum"], 5);
    let request = store.last_search();
    let Some(Condition::Field(condition)) = request.filter else {
        panic!("the filter has one field");
    };
    assert_eq!(condition.test, Test::Eq("travel".into()));
    assert_eq!((request.top, request.skip), (1, 2));
}

#[test]
fn test_create_search_tool_validates_params() {
    let tool = || SearchTool::new(FakeStore::new().records());
    let count = || Param::new("top", ParamType::Integer).default_value(1);
    let wrong = ErrorKind::InvalidValue;
    let built = tool().top(count().maximum(5)).build();
    assert_error(built, wrong, "minimum");
    let built = tool().top(count().minimum(1)).build();
    assert_error(built, wrong, "finite integer maximum");
    let filter = Filter::eq("id", Param::new("record_id", ParamType::Text)).and(Filter::eq(
        "text",
        Param::new("record_id", ParamType::Integer),
    ));
    assert_error(
        tool().filter(filter).build(),
        wrong,
        "conflicting declarations",
    );
}

#[tokio::test]
async fn test_create_search_tool_enforces_paging_limits_and_result_cap() {
    let store = FakeStore::new();
    let results =
        (0..3).map(|index| Ok(SearchResult::new(stored(&index.to_string(), "record"), 0.9)));
    store.seen().results = Some(results.collect());
    let skip = Param::new("skip", ParamType::Integer);
    let tool = SearchTool::new(store.records())
        .top(top(2))
        .skip(skip.default_value(0).minimum(0).maximum(4))
        .build()
        .unwrap();
    let arguments = object(json!({"query": "records", "top": 2, "skip": 4}));
    let contents = tool
        .invoke(arguments, ToolContext::default())
        .await
        .unwrap();
    assert_eq!(contents.len(), 2);

    let (path, text) = call_error(&tool, json!({"query": "records", "top": 3})).await;
    assert!(
        path == "top" && text.contains("must be at most 2"),
        "{text}"
    );
    let (path, text) = call_error(&tool, json!({"query": "records", "skip": 5})).await;
    assert!(
        path == "skip" && text.contains("must be at most 4"),
        "{text}"
    );
    let filter = Filter::eq("text", category());
    let tool = SearchTool::new(store.records())
        .filter(filter)
        .build()
        .unwrap();
    let (path, text) = call_error(&tool, json!({"query": "records", "category": "other"})).await;
    assert!(
        path == "category" && text.contains("must be one of"),
        "{text}"
    );
}

#[tokio::test]
async fn test_create_search_tool_supports_multimodal_results() {
    let tool = SearchTool::new(store_with_one().records())
        .map(|found: SearchResult<Record>| -> Result<Vec<Content>> {
            let image = Content::uri("https://example.com/result.png", Some("image/png"))?;
            Ok(vec![Content::text(found.record.text), image])
        })
        .build()
        .unwrap();
    let arguments = object(json!({"query": "first"}));
    let contents = tool
        .invoke(arguments, ToolContext::default())
        .await
        .unwrap();
    let types: Vec<_> = contents.iter().map(Content::type_name).collect();
    assert_eq!(types, ["text", "uri"]);
}

#[tokio::test]
async fn test_create_search_tool_uses_msgspec_for_default_result_mapping() {
    let tool = SearchTool::new(store_with_one().records()).build().unwrap();
    let answer = call(&tool, json!({"query": "first"})).await.unwrap();
    assert_eq!(properties(&tool), ["query"]);
    assert_eq!(answer["record"]["id"], "one");
    assert_eq!(answer["score"], 0.9);
}

#[tokio::test]
async fn test_create_search_tool_defers_unsupported_type_to_search() {
    let collection = FakeStore::new().only_vector_search().records();
    let tool = SearchTool::new(collection)
        .mode(SearchMode::KeywordHybrid)
        .build()
        .unwrap();
    let (_, text) = call_error(&tool, json!({"query": "query"})).await;
    assert!(
        text.contains("Unsupported") && text.contains("not supported"),
        "{text}"
    );
}

/// Anything that can search.
struct SearchOnly;

impl VectorSearch<Record> for SearchOnly {
    fn search(&self, _: Search) -> BoxFuture<'_, Result<SearchResults<Record>>> {
        Box::pin(std::future::ready(Ok(SearchResults::new(Vec::new()))))
    }
}

#[tokio::test]
async fn test_search_protocol_and_tool_factory_only_require_search() {
    let tool = SearchTool::new(SearchOnly).build().unwrap();
    assert_eq!(tool.name(), "search");
    let arguments = object(json!({"query": "query"}));
    let found = tool.invoke(arguments, ToolContext::default()).await;
    assert_eq!(found.unwrap(), [Content::text("[]")]);
}

/// The rules for a filter hold also when nobody knows the fields.
#[tokio::test]
async fn test_definitionless_search_still_validates_portable_filter_structure() {
    let build = |filter: Filter| SearchTool::new(SearchOnly).filter(filter).build();
    let nested = Filter::new(
        "text",
        "provider.native",
        vec![Param::new("hidden", ParamType::Text)],
    );
    assert_error(
        build(nested),
        ErrorKind::InvalidValue,
        "entire Filter value",
    );

    let number = Param::new("text", ParamType::Integer);
    let tool = build(Filter::contains_text("text", number)).unwrap();
    let (_, text) = call_error(&tool, json!({"query": "query", "text": 1})).await;
    assert!(text.contains("must be a string"), "{text}");

    let list = |name: &str| Param::new(name, ParamType::list_of(ParamType::Text));
    let filter = Filter::is_in("first", list("first")).and(Filter::is_in("second", list("second")));
    let arguments = json!({"query": "query", "first": vec!["one"; 40], "second": vec!["two"; 40]});
    let (_, text) = call_error(&build(filter).unwrap(), arguments).await;
    assert!(text.contains("more than 64 nodes"), "{text}");
}
