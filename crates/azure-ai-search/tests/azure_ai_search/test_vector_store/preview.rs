//! What only a preview version has.

use agent_framework_azure_ai_search::{
    ApiVersion, AzureSearchStore, IndexOptions, SearchConnection,
};
use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::testing::{Answer, FakeService};
use agent_framework_vectors::{Definition, Field, FieldType, Filter, Search};
use serde_json::json;

use crate::support::{
    OPTIONS, PREVIEW, Person, Table, collection, definition, find, last, open, preview, service,
    store, vector, version,
};

const IDENTITY: &str = "x-ms-query-source-authorization";

fn table(connection: SearchConnection) -> Table {
    open(&AzureSearchStore::new(connection), definition()).unwrap()
}

#[tokio::test]
async fn test_preview_opt_in_required() {
    let (service, table_) = collection();
    let person = Person::new("token");
    let connection = SearchConnection::over(service.clone()).for_person(person.clone());
    let strict = vector().provider_option("vector_filter_mode", "strictPostFilter");
    for error in [
        find(&table_, vector().score_threshold(0.7)).await.map(drop),
        find(&table_, strict).await.map(drop),
        table(connection).get(["one"]).await.map(drop),
    ] {
        assert_eq!(error.unwrap_err().kind(), ErrorKind::Unsupported);
    }
    assert_eq!(person.asked(), 0);
    assert!(service.seen().is_empty());
}

#[tokio::test]
async fn test_native_threshold_models_and_identity() {
    let service = service();
    let person = Person::new("test-token");
    let table = table(preview(&service).for_person(person.clone()));
    let search = vector().score_threshold(0.7).skip(2);
    find(&table, search.clone()).await.unwrap();
    let seen = service.seen();
    let threshold = json!({ "kind": "searchScore", "value": 0.7 });
    assert_eq!(seen[0].body["vectorQueries"][0]["threshold"], threshold);
    assert_eq!(seen[0].body["skip"], 2);
    assert_eq!(seen[0].header(IDENTITY), "test-token");
    assert_eq!(seen[0].param("api-version"), Some(PREVIEW));
    assert_eq!(person.asked(), 1);
    let search = search.provider_option("vector_threshold", threshold);
    let error = find(&table, search).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("cannot be combined"), "{error}");
}

/// The version is a value of its own type, so a text with more in it never comes into an address.
#[tokio::test]
async fn test_preview_gate_checks_actual_sdk_request() {
    for wrong in ["", "2026-04-01&api-version=2026-08-01-preview", "latest"] {
        let error = wrong.parse::<ApiVersion>().unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
    let service = service();
    let connection = SearchConnection::over(service.clone()).api_version(version("2026-04-01"));
    let search = vector().score_threshold(0.7);
    let error = find(&table(connection), search).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert!(error.message().contains("2026-05-01-preview"), "{error}");
    assert!(service.seen().is_empty());
}

#[tokio::test]
async fn test_injected_unsupported_api_fails_before_network() {
    for wrong in ["2026-04-01", "2024-05-01-preview"] {
        let service = FakeService::unused();
        let connection = SearchConnection::over(service.clone()).api_version(version(wrong));
        let person = Person::new("caller-token");
        let strict = vector().provider_option("vector_filter_mode", "strictPostFilter");
        let plain = table(connection.clone());
        for result in [
            find(&plain, vector().score_threshold(0.7)).await,
            find(&plain, strict).await,
            find(&table(connection.for_person(person.clone())), vector()).await,
        ] {
            let error = result.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Unsupported);
            assert!(error.message().contains(wrong), "{error}");
        }
        assert_eq!(person.asked(), 0);
        assert!(service.seen().is_empty());
    }
}

fn hybrid() -> Search {
    let threshold = json!({ "kind": "vectorSimilarity", "value": 0.8 });
    Search::text("hotel")
        .with_vector([1.0_f32, 0.0, 0.0])
        .hybrid()
        .provider_option("vector_threshold", threshold)
        .provider_option("hybrid_search", json!({ "max_text_recall_size": 200 }))
}

#[tokio::test]
async fn test_native_hybrid_threshold_and_recall() {
    let service = service();
    find(&table(preview(&service)), hybrid()).await.unwrap();
    let request = last(&service);
    let threshold = json!({ "kind": "vectorSimilarity", "value": 0.8 });
    assert_eq!(request["vectorQueries"][0]["threshold"], threshold);
    assert_eq!(request["hybridSearch"], json!({ "maxTextRecallSize": 200 }));
    let old = SearchConnection::over(service.clone()).api_version(version("2025-08-01-preview"));
    let error = find(&table(old), hybrid()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert_eq!(service.seen().len(), 1);
}

#[tokio::test]
async fn test_async_identity_empty_token_and_sdk_request() {
    let service = service();
    let person = Person::new("first");
    let table = table(preview(&service).for_person(person.clone()));
    table.get(["one"]).await.unwrap();
    assert_eq!(service.seen()[0].header(IDENTITY), "first");
    person.change("");
    let error = table.get(["one"]).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("empty authorization"), "{error}");
    assert_eq!(service.seen().len(), 1);
}

#[tokio::test]
async fn test_permission_schema_uses_current_preview_api() {
    let users = Field::data("users", FieldType::list_of(FieldType::Text)).indexed();
    let definition = Definition::new([
        Field::key("key", FieldType::Text),
        users.provider_option(OPTIONS, json!({ "permission_filter": "userIds" })),
    ])
    .unwrap();
    let service = FakeService::in_order(vec![
        Answer::Json(404, json!({})),
        Answer::Json(201, json!({})),
    ]);
    let options = IndexOptions::new().part("permissionFilterOption", "enabled");
    let store = AzureSearchStore::new(preview(&service)).with_index_options(options.clone());
    let table = open(&store, definition.clone()).unwrap();
    table.ensure_exists().await.unwrap();
    let index = last(&service);
    assert_eq!(index["fields"][1]["permissionFilter"], "userIds");
    assert_eq!(index["permissionFilterOption"], "enabled");
    let old = SearchConnection::over(service).api_version(version("2026-05-01-preview"));
    for options in [options, IndexOptions::new()] {
        let old = AzureSearchStore::new(old.clone()).with_index_options(options);
        let error = open(&old, definition.clone()).map(drop).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported);
        assert!(error.message().contains("2026-08-01"), "{error}");
    }
}

#[tokio::test]
async fn test_real_preview_sdk_threshold_identity_and_recall_wire() {
    let service = service();
    let person = Person::new("caller-identity-token");
    let table = table(preview(&service).for_person(person));
    let search = hybrid().filter(Filter::eq("active", true));
    find(&table, search).await.unwrap();
    let seen = service.seen();
    assert_eq!(seen.len(), 1);
    let query = &seen[0].body["vectorQueries"][0];
    let threshold = json!({ "kind": "vectorSimilarity", "value": 0.8 });
    assert_eq!(query["threshold"], threshold);
    assert_eq!(seen[0].body["hybridSearch"]["maxTextRecallSize"], 200);
    assert_eq!(seen[0].body["filter"], "active eq true");
    assert_eq!(seen[0].header(IDENTITY), "caller-identity-token");
    assert_eq!(query.get("filterOverride"), None);
}

#[tokio::test]
async fn test_preview_cursor_listing_options() {
    let next = "https://other.example/indexes?continuationToken=a%2Fb&api-version=2020-01-01";
    let service = FakeService::in_order(vec![
        Answer::Json(
            200,
            json!({ "value": [{ "name": "af-first" }], "@odata.nextLink": next }),
        ),
        Answer::Json(200, json!({ "value": [{ "name": "af-second" }] })),
    ]);
    let options: JsonMap = serde_json::from_value(json!({
        "search": "af-",
        "search_type": "prefix",
        "page_size": 1,
    }))
    .unwrap();
    let names = AzureSearchStore::new(preview(&service));
    let names = names.list_collections(&options).await.unwrap();
    assert_eq!(names, ["af-first", "af-second"]);
    let seen = service.seen();
    assert_eq!(seen[0].param("search"), Some("af-"));
    assert_eq!(seen[0].param("searchType"), Some("prefix"));
    assert_eq!(seen[0].param("pageSize"), Some("1"));
    assert_eq!(
        (seen[0].param("$top"), seen[0].param("$skip")),
        (None, None)
    );
    // The next page comes from the same service with the same version, whatever the link says.
    assert_eq!(seen[1].path, "indexes");
    assert_eq!(seen[1].param("continuationToken"), Some("a/b"));
    assert_eq!(seen[1].param("api-version"), Some(PREVIEW));
    let old = store(&service).list_collections(&options).await;
    let error = old.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert!(error.message().contains("2026-08-01"), "{error}");
    assert_eq!(service.seen().len(), 2);
}
