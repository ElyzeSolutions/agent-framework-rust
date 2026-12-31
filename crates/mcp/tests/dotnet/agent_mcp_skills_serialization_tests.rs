//! What the answers to `skills/list` and `skills/get` must look like.

use agent_framework_skills::SkillsSource as _;
use serde_json::{Value, json};

use crate::kit::{
    Shop, TEXT, all, by_person, entry, find, got, list, list_for, load_failure, one, person,
    refused, text, with,
};

/// A server whose answer to `skills/get` is this one. The first file of the skill is wrong, so the next search asks for it.
async fn asked_again(answer: Value) -> (Shop, agent_framework_mcp::McpSkillCatalog) {
    let shop = Shop::new(list_for(60_000, [entry()]))
        .reads(|_| Ok(text(&format!("{TEXT}\nChanged."))))
        .on("skills/get", move |_| Ok(answer.clone()));
    let catalog = shop.catalog();
    load_failure(&one(&catalog).await).await;
    (shop, catalog)
}

#[tokio::test]
async fn deserialize_cache_scope_matches_resource_sdk_and_round_trips_known_scopes() {
    for (scope, is_private) in [
        (None, false),
        (Some(Value::Null), false),
        (Some(json!("public")), false),
        (Some(json!("PUBLIC")), false),
        (Some(json!("private")), true),
        (Some(json!("PRIVATE")), true),
    ] {
        let of = |answer: Value| match &scope {
            Some(scope) => with(answer, "/cacheScope", scope.clone()),
            None => answer,
        };
        let shop = Shop::new(of(list([entry()])));
        assert_eq!(find(&shop.catalog()).await.is_err(), is_private);
        let catalog = by_person(shop.catalog());
        assert_eq!(catalog.skills(&person("A")).await.unwrap().len(), 1);

        let answer = json!({"resultType": "complete", "skill": entry()});
        let (_, catalog) = asked_again(of(answer)).await;
        assert_eq!(find(&catalog).await.is_err(), is_private);
    }
}

#[tokio::test]
async fn deserialize_invalid_cache_scope_throws() {
    for scope in [
        json!("future"),
        json!(""),
        json!(42),
        json!(true),
        json!({"nested": [1, 2]}),
        json!([{"nested": true}]),
    ] {
        let listing = with(list([]), "/cacheScope", scope.clone());
        refused(&Shop::new(listing).catalog()).await;
        let answer = with(got(entry(), 60_000), "/cacheScope", scope);
        let (shop, catalog) = asked_again(answer).await;
        refused(&catalog).await;
        assert_eq!(shop.gets(), 1);
    }
}

#[tokio::test]
async fn deserialize_frontmatter_invalid_license_type_throws() {
    for license in [json!(42), json!(true), json!({}), json!([])] {
        let entry = with(entry(), "/frontmatter/license", license);
        refused(&Shop::new(list([entry])).catalog()).await;
    }
}

const NO_NUMBERS: [fn() -> Value; 4] =
    [|| json!("1000"), || json!(true), || json!({}), || json!([])];

#[tokio::test]
async fn deserialize_get_invalid_time_to_live_throws() {
    for ttl in NO_NUMBERS {
        let (_, catalog) = asked_again(got(entry(), ttl())).await;
        refused(&catalog).await;
    }
}

#[tokio::test]
async fn deserialize_invalid_time_to_live_throws() {
    for ttl in NO_NUMBERS {
        refused(&Shop::new(list_for(ttl(), [])).catalog()).await;
    }
}

#[tokio::test]
async fn deserialize_invalid_result_throws() {
    // The SDK refuses an answer that is no object, so there is no test for it here.
    for answer in [
        json!({}),
        json!({"resultType": "complete"}),
        json!({"skills": []}),
        json!({"resultType": "complete", "skills": null}),
        json!({"resultType": "complete", "skills": {}}),
        json!({"resultType": "complete", "skills": "[]"}),
        json!({"resultType": "complete", "skills": [42]}),
        json!({"resultType": "complete", "skills": [[]]}),
        json!({"resultType": null, "skills": []}),
        json!({"resultType": 42, "skills": []}),
        json!({"resultType": true, "skills": []}),
        json!({"resultType": [], "skills": []}),
        json!({"ResultType": "complete", "skills": []}),
        json!({"resultType": "complete", "Skills": []}),
        json!({"resultType": "complete", "skills": [], "nextCursor": 42}),
        json!({"resultType": "complete", "skills": [], "nextCursor": true}),
        json!({"resultType": "complete", "skills": [], "nextCursor": []}),
        json!({"resultType": "complete", "skills": [], "nextCursor": {}}),
    ] {
        let shop = Shop::new(answer);
        refused(&shop.catalog()).await;
        assert_eq!(shop.fake.methods(), ["skills/list"]);
    }
}

#[tokio::test]
async fn deserialize_invalid_skill_field_throws() {
    for (field, value) in [
        ("uri", json!(null)),
        ("uri", json!(42)),
        ("uri", json!(true)),
        ("frontmatter", json!(null)),
        ("frontmatter", json!([])),
        ("frontmatter", json!("metadata")),
        ("resources", json!(null)),
        ("resources", json!({})),
        ("resources", json!(false)),
        ("resources", json!("Dynamic")),
        ("resources", json!("unknown")),
        ("resources", json!([42])),
        ("resources", json!([[]])),
        ("resources", json!([{}])),
    ] {
        let entry = with(entry(), &format!("/{field}"), value);
        refused(&Shop::new(list([entry.clone()])).catalog()).await;
        let (_, catalog) = asked_again(got(entry, 60_000)).await;
        refused(&catalog).await;
    }
}

#[tokio::test]
async fn deserialize_invalid_integrity_field_throws() {
    for (field, value) in [
        ("digest", json!(null)),
        ("digest", json!(42)),
        ("digest", json!(true)),
        ("digest", json!([])),
        ("size", json!(null)),
        ("size", json!("12")),
        ("size", json!(false)),
        ("size", json!([])),
        ("size", json!(1.5)),
        ("size", json!(9_223_372_036_854_775_808_u64)),
    ] {
        let entry = with(entry(), &format!("/resources/1/{field}"), value);
        refused(&Shop::new(list([entry])).catalog()).await;
    }
    assert_eq!(all(&Shop::new(list([entry()])).catalog()).await.len(), 1);
}
