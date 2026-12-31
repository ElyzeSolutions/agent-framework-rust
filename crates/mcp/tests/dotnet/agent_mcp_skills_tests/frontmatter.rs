//! The metadata of the list must be the metadata of the file.

use serde_json::{Value, json};

use crate::kit::{
    ROOT, SKILL, Shop, TEXT, entry, entry_with, got, list, list_for, load, load_failure, one,
    refused, text, with,
};

/// A skill whose list has these fields, and whose file has these lines.
fn skill(listed: Value, lines: &str) -> (Shop, String) {
    let content = format!(
        "---\nname: unit-converter\ndescription: Convert units.\n{lines}\n---\nInstructions."
    );
    let mut entry = entry_with(ROOT, &content);
    for (key, value) in listed.as_object().unwrap() {
        entry["frontmatter"][key] = value.clone();
    }
    let answer = content.clone();
    let shop = Shop::with(entry).reads(move |_| Ok(text(&answer)));
    (shop, content)
}

#[tokio::test]
async fn get_skills_async_metadata_projects_only_advertised_dictionary_values_async() {
    let metadata = json!({
        "Owner": "Example",
        "owner": "Other",
        "count": 42,
        "enabled": true,
        "empty": null,
        "nested": {"items": [1, "two"]},
        "originaljson": "Server-provided value",
    });
    let entry = with(entry(), "/frontmatter/metadata", metadata);
    let skill = Shop::new(list([entry])).skill().await;
    // The metadata of a skill is text. Another value is its JSON. `Owner` and `owner` are two keys.
    let found = json!(skill.frontmatter().metadata);
    assert_eq!(
        found,
        json!({
            "Owner": "Example",
            "owner": "Other",
            "count": "42",
            "enabled": "true",
            "empty": "null",
            "nested": r#"{"items":[1,"two"]}"#,
            "originaljson": "Server-provided value",
        })
    );
}

#[tokio::test]
async fn get_skills_async_non_object_metadata_throws_async() {
    for metadata in [json!(42), json!(true), json!("text"), json!([])] {
        let entry = with(entry(), "/frontmatter/metadata", metadata);
        refused(&Shop::new(list([entry])).catalog()).await;
    }
}

#[tokio::test]
async fn get_skills_async_valid_compatibility_verifies_advertised_value_async() {
    for value in [json!(null), json!(""), json!("a".repeat(500))] {
        let line = format!("compatibility: {value}");
        let (shop, content) = skill(json!({"compatibility": value}), &line);
        let skill = shop.skill().await;
        assert_eq!(load(&skill).await.unwrap(), content);
        assert_eq!(skill.frontmatter().metadata, None);
        assert_eq!(skill.frontmatter().compatibility(), None);
    }
}

#[tokio::test]
async fn get_content_async_any_frontmatter_difference_throws_without_caching_or_refreshing_async() {
    let nested = json!({"future": {"nested": [true, 42]}});
    for (listed, lines, place) in [
        (json!({"license": "MIT"}), "license: Apache-2.0", "/license"),
        (
            json!({"compatibility": "Any runtime"}),
            "compatibility: Other runtime",
            "/compatibility",
        ),
        (
            json!({"allowed-tools": "read"}),
            "allowed-tools: write",
            "/allowed-tools",
        ),
        (
            json!({"metadata": {"owner": "Example"}}),
            "metadata: {owner: Other}",
            "/metadata/owner",
        ),
        (
            nested.clone(),
            "future: {nested: [true, 43]}",
            "/future/nested/1",
        ),
        (
            nested.clone(),
            "future: {nested: [42, true]}",
            "/future/nested/0",
        ),
        (nested, "future: {nested: [true]}", "/future/nested/1"),
        (
            json!({"future": {"a/b~c": "first"}}),
            "future: {a/b~c: second}",
            "/future/a~1b~0c",
        ),
        (
            json!({"metadata": {"Owner": "Example"}}),
            "metadata: {owner: Example}",
            "/metadata/owner",
        ),
        (json!({"future": 42}), "future: '42'", "/future"),
        (json!({"future": true}), "future: 'true'", "/future"),
        (json!({"future": " text "}), "future: text", "/future"),
        (json!({"future": null}), "", "/future"),
        (json!({}), "future: null", "/future"),
        (
            json!({"future": 9_007_199_254_740_992_i64}),
            "future: 9007199254740993",
            "/future",
        ),
        (
            json!({"future": 0.123_456_78}),
            "future: 0.12345679",
            "/future",
        ),
    ] {
        let (shop, _) = skill(listed, lines);
        let catalog = shop.catalog();
        let skill = one(&catalog).await;
        for _ in 0..2 {
            let text = load_failure(&skill).await;
            let expected = format!("JSON pointer '{place}'");
            assert!(text.contains(SKILL) && text.contains(&expected), "{text}");
        }
        assert_eq!(shop.read().len(), 2);
        one(&catalog).await;
        assert_eq!(shop.gets(), 0);
    }
}

#[tokio::test]
async fn get_content_async_complete_equivalent_frontmatter_returns_and_caches_content_async() {
    let content = r#"---
future:
  nested: [true, 1.0e2, null, {}, []]
  integer: 9007199254740993
metadata: {Owner: Example, owner: Other}
allowed-tools: read write
compatibility: Any runtime
license: 'MIT'
description: >-
  Convert
  units.
name: "unit\u002dconverter"
---
# Instructions
Not YAML: [
"#;
    let frontmatter = json!({
        "name": "unit-converter",
        "description": "Convert units.",
        "license": "MIT",
        "compatibility": "Any runtime",
        "allowed-tools": "read write",
        "metadata": {"owner": "Other", "Owner": "Example"},
        "future": {
            "integer": 9_007_199_254_740_993_i64,
            "nested": [true, 100, null, {}, []],
        },
    });
    let entry = with(entry_with(ROOT, content), "/frontmatter", frontmatter);
    let shop = Shop::with(entry).reads(move |_| Ok(text(content)));
    let skill = shop.skill().await;
    assert_eq!(load(&skill).await.unwrap(), content);
    assert_eq!(load(&skill).await.unwrap(), content);
    assert_eq!(shop.read().len(), 1);
    let found = skill.frontmatter();
    assert_eq!(found.license.as_deref(), Some("MIT"));
    assert_eq!(found.compatibility(), None);
    assert_eq!(found.allowed_tools, None);
    assert_eq!(found.metadata.as_ref().unwrap()["Owner"], "Example");
}

#[tokio::test]
async fn get_content_async_unsupported_frontmatter_throws_without_caching_async() {
    for lines in [
        "future: {value: first, value: second}",
        "future: &anchor value",
        "future: *missing",
        "future: !custom value",
        "future: [invalid",
        "future: {42: value}",
    ] {
        let (shop, _) = skill(json!({}), lines);
        let skill = shop.skill().await;
        for _ in 0..2 {
            let text = load_failure(&skill).await;
            let is_named = text.contains(SKILL);
            assert!(
                text.contains("contains invalid frontmatter") && is_named,
                "{text}"
            );
        }
        assert_eq!(shop.read().len(), 2);
    }
}

#[tokio::test]
async fn get_content_async_refreshed_frontmatter_uses_skills_get_snapshot_async() {
    let content =
        "---\nname: unit-converter\ndescription: Convert units.\nlicense: MIT\n---\nInstructions.";
    for license in ["MIT", "Apache-2.0"] {
        let refreshed = with(
            entry_with(ROOT, content),
            "/frontmatter/license",
            json!(license),
        );
        let shop = Shop::new(list_for(60_000, [entry()])).reads(move |_| Ok(text(content)));
        shop.next("resources/read", Ok(text(&format!("{TEXT}\nChanged."))));
        shop.next("skills/get", Ok(got(refreshed, 60_000)));
        let catalog = shop.catalog();
        load_failure(&one(&catalog).await).await;
        let refreshed = one(&catalog).await;
        if license == "MIT" {
            assert_eq!(load(&refreshed).await.unwrap(), content);
            assert_eq!(load(&refreshed).await.unwrap(), content);
            assert_eq!(shop.read().len(), 2);
        } else {
            for _ in 0..2 {
                let text = load_failure(&refreshed).await;
                assert!(text.contains("JSON pointer '/license'"), "{text}");
            }
            assert_eq!(shop.read().len(), 3);
        }
    }
}
