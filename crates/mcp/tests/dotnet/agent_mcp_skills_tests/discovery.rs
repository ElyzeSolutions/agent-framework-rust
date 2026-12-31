//! Asks for the pages of the list.

use std::sync::{Arc, Mutex};

use agent_framework_mcp::{CatalogLimits, McpError, McpServer, McpSkillCatalog};
use serde_json::{Value, json};

use crate::kit::{
    CHECKLIST, INTERNAL, ROOT, SKILL, Shop, TEXT, all, code, document_failure, dynamic, entry,
    entry_at, entry_with, file, find, limits, list, load, load_failure, one, refused, text, with,
    words,
};
use crate::support::gate::Gate;
use crate::support::http::speak;
use crate::support::record::Recorder;

/// A server whose pages come in this order. The last one is for all requests after it.
fn pages(pages: Vec<Value>) -> Shop {
    let last = pages.last().unwrap().clone();
    let shop = Shop::new(last);
    for page in &pages[..pages.len() - 1] {
        shop.next("skills/list", Ok(page.clone()));
    }
    shop
}

fn page(skills: Vec<Value>, next: &str) -> Value {
    with(list(skills), "/nextCursor", json!(next))
}

fn limited(shop: &Shop, change: impl FnOnce(&mut CatalogLimits)) -> McpSkillCatalog {
    shop.catalog().limits(limits(change)).unwrap()
}

#[tokio::test]
async fn get_skills_async_list_request_projects_frontmatter_and_includes_request_metadata_async() {
    let entry = with(entry(), "/frontmatter/license", json!("MIT"));
    let entry = with(entry, "/frontmatter/future-field", json!({"nested": 42}));
    let extensions = json!({"extensions": {"io.modelcontextprotocol/skills": {}}});
    let remote = speak(false, extensions, move |_| list([entry.clone()])).await;
    let server = McpServer::http("skills", remote.url());

    let skill = one(&McpSkillCatalog::new(server.build().unwrap())).await;

    assert_eq!(skill.frontmatter().name(), "unit-converter");
    assert_eq!(skill.frontmatter().description(), "Convert units.");
    assert_eq!(skill.frontmatter().license.as_deref(), Some("MIT"));
    assert_eq!(skill.frontmatter().metadata, None);
    let calls = remote.calls("skills/list");
    assert_eq!(calls.len(), 1);
    let params = &calls[0].body["params"];
    assert_eq!(params.get("cursor"), None);
    let meta = |name: &str| &params["_meta"][format!("io.modelcontextprotocol/{name}")];
    assert_eq!(meta("protocolVersion"), "2026-07-28");
    assert!(meta("clientCapabilities").is_object());
    assert!(meta("clientInfo").is_object());
}

#[tokio::test]
async fn get_skills_async_filter_decorator_filters_by_skill_uri_async() {
    let roots = [
        "skill://FIRST/%73cope/unit-converter/",
        "skill://first/%73cope/unit-converter/",
    ];
    for (included, count) in [
        ("skill://FIRST/%73cope/unit-converter/SKILL.md", 1),
        ("skill://first/%73cope/unit-converter/SKILL.md", 1),
        ("skill://first/scope/unit-converter/SKILL.md", 0),
    ] {
        let shop = Shop::new(list(roots.map(entry_at)));
        let catalog = shop.catalog().filter(move |uri, _| uri == included);
        assert_eq!(all(&catalog).await.len(), count, "{included}");
        assert!(shop.read().is_empty());
    }
}

#[tokio::test]
async fn get_skills_async_resource_reads_preserve_original_uri_async() {
    let root = "skill://FIRST/%73cope/unit-converter/";
    let shop = Shop::with(entry_at(root));
    let skill = shop.skill().await;
    load(&skill).await.unwrap();
    let words = words(&skill, "references/checklist.md").await;
    assert_eq!(words.as_deref(), Some("Checklist."));
    let expected = ["SKILL.md", "references/checklist.md"].map(|path| format!("{root}{path}"));
    assert_eq!(shop.read(), expected);
}

#[tokio::test]
async fn get_skills_async_paginated_list_follows_opaque_cursors_and_empty_pages_async() {
    for first in ["", "opaque cursor:+/=\u{e9}"] {
        let shop = pages(vec![
            page(vec![entry_at("skill://first/unit-converter/")], first),
            page(vec![], "last-page"),
            list([entry_at("skill://second/unit-converter/")]),
        ]);
        let skills = all(&shop.catalog()).await;
        let seen = shop.fake.seen("skills/list").into_iter();
        let cursors: Vec<_> = seen
            .map(|seen| seen.params.get("cursor").cloned())
            .collect();
        assert_eq!(
            cursors,
            [None, Some(json!(first)), Some(json!("last-page"))]
        );
        assert_eq!(skills.len(), 2);
        assert!(shop.read().is_empty());
        for skill in &skills {
            words(skill, "references/checklist.md").await.unwrap();
        }
        let expected = ["first", "second"]
            .map(|root| format!("skill://{root}/unit-converter/references/checklist.md"));
        assert_eq!(shop.read(), expected);
    }
}

#[tokio::test]
async fn get_skills_async_page_limit_includes_empty_pages_and_does_not_send_extra_request_async() {
    for (limit, expected) in [(None, 10), (Some(2), 2), (Some(11), 11)] {
        for is_exceeded in [false, true] {
            let calls = Mutex::new(0);
            let shop = Shop::new(Value::Null).on("skills/list", move |_| {
                let mut calls = calls.lock().unwrap();
                *calls += 1;
                Ok(if is_exceeded || *calls < expected {
                    page(vec![], &format!("page-{calls}"))
                } else {
                    list([])
                })
            });
            let catalog = limited(&shop, |limits| limits.pages = limit.unwrap_or(limits.pages));
            if is_exceeded {
                let text = refused(&catalog).await;
                assert!(text.contains(&format!("page count ({expected})")), "{text}");
            } else {
                assert!(all(&catalog).await.is_empty());
            }
            assert_eq!(shop.lists(), expected);
        }
    }
}

#[tokio::test]
async fn get_skills_async_repeated_cursor_throws_async() {
    for (cursors, calls) in [(vec!["a", "a"], 2), (vec!["a", "b", "a"], 3)] {
        let cursors = cursors.into_iter();
        let shop = pages(cursors.map(|next| page(vec![entry()], next)).collect());
        let text = refused(&shop.catalog()).await;
        assert!(text.contains("repeated pagination cursor"), "{text}");
        assert_eq!(shop.lists(), calls);
    }
}

#[tokio::test]
async fn get_skills_async_cursors_differing_only_by_case_are_distinct_async() {
    let shop = pages(vec![page(vec![], "A"), page(vec![], "a"), list([])]);
    assert!(all(&shop.catalog()).await.is_empty());
    assert_eq!(shop.lists(), 3);
}

#[tokio::test]
async fn get_skills_async_invalid_later_page_throws_instead_of_returning_partial_catalog_async() {
    for invalid in [
        json!({}),
        json!({"resultType": "unknown", "skills": []}),
        json!({"resultType": "complete", "skills": [null]}),
        json!({"resultType": "complete", "skills": [], "nextCursor": 42}),
    ] {
        let shop = pages(vec![page(vec![entry()], "next"), invalid]);
        refused(&shop.catalog()).await;
        assert_eq!(shop.lists(), 2);
        assert!(shop.read().is_empty());
    }
}

#[tokio::test]
async fn get_skills_async_later_page_error_propagates_without_reading_resources_async() {
    let error = McpError::rpc(INTERNAL, "Cannot list next page.");
    let shop = Shop::new(list([])).on("skills/list", move |params| {
        if params["cursor"].is_null() {
            return Ok(page(vec![entry()], "next"));
        }
        Err(error.clone())
    });
    let error = find(&shop.catalog()).await.err().unwrap();
    assert_eq!(code(&error), Some(INTERNAL));
    assert_eq!(shop.lists(), 2);
    assert!(shop.read().is_empty());
}

#[tokio::test]
async fn get_skills_async_skill_limit_counts_entries_across_pages_including_duplicates_async() {
    for (limit, count, is_exceeded) in [
        (None, 99, false),
        (None, 100, false),
        (None, 101, true),
        (Some(2), 2, false),
        (Some(2), 3, true),
        (Some(101), 101, false),
    ] {
        let shop = pages(vec![
            page(vec![entry()], "next"),
            list(vec![entry(); count - 1]),
        ]);
        let catalog = limited(&shop, |limits| {
            limits.skills = limit.unwrap_or(limits.skills);
        });
        if is_exceeded {
            let text = refused(&catalog).await;
            let expected = format!("skill count ({})", limit.unwrap_or(100));
            assert!(text.contains(&expected), "{text}");
        } else {
            assert_eq!(all(&catalog).await.len(), count);
        }
        assert_eq!(shop.lists(), 2);
    }
}

#[tokio::test]
async fn get_skills_async_large_unknown_fields_are_accepted_across_pages_async() {
    for count in [1, 2] {
        let padding = json!("x".repeat(10 * 1024 * 1024 / count));
        let large = |page| with(page, "/unknown", padding.clone());
        let mut all_pages = vec![large(list([entry()]))];
        if count == 2 {
            all_pages.insert(0, large(page(vec![entry()], "page-1")));
        }
        let shop = pages(all_pages);
        assert_eq!(all(&shop.catalog()).await.len(), count);
        assert_eq!(shop.lists(), count);
    }
}

#[tokio::test]
async fn get_skills_async_skill_limit_rejects_excess_entries_before_typed_deserialization_async() {
    let shop = Shop::new(list([entry(), json!({})]));
    let text = refused(&limited(&shop, |limits| limits.skills = 1)).await;
    assert!(text.contains("skill count (1)"), "{text}");
}

#[tokio::test]
async fn get_skills_async_resource_count_limit_includes_instructions_async() {
    for configured in [None, Some(1), Some(3), Some(513)] {
        let limit = configured.unwrap_or(512);
        for excess in [0, 1] {
            let mut files = vec![file(SKILL, TEXT)];
            for index in 1..limit + excess {
                let uri = format!("skill://unit-converter/file-{index}.txt");
                files.push(file(&uri, "Checklist."));
            }
            let shop = Shop::new(list([with(entry(), "/resources", json!(files))]));
            let catalog = limited(&shop, |limits| limits.resources = limit);
            if excess == 0 {
                one(&catalog).await;
                continue;
            }
            let text = refused(&catalog).await;
            let expected = format!(
                "lists {} resources, exceeding the maximum of {limit}",
                limit + 1
            );
            assert!(text.contains(&expected), "{text}");
        }
    }
}

#[tokio::test]
async fn get_skills_async_dynamic_resource_count_limit_uses_configured_limit_async() {
    for limit in [1, 3, 513] {
        let shop = Shop::with(dynamic());
        let skill = one(&limited(&shop, |limits| limits.resources = limit)).await;
        let loaded = load(&skill).await.unwrap();
        for index in 1..limit {
            words(&skill, &format!("references/file-{index}.md"))
                .await
                .unwrap();
        }
        let text = document_failure(&skill, "references/one-too-many.md").await;
        assert!(
            text.contains(&format!("limit of {limit} entries")),
            "{text}"
        );
        assert_eq!(load(&skill).await.unwrap(), loaded);
        assert_eq!(shop.read().len(), limit + 1);
    }
}

#[tokio::test]
async fn constructor_invalid_discovery_limit_throws() {
    let shop = Shop::new(list([]));
    for (name, wrong) in [
        ("pages", limits(|limits| limits.pages = 0)),
        ("skills", limits(|limits| limits.skills = 0)),
        ("resources", limits(|limits| limits.resources = 0)),
        ("bytes", limits(|limits| limits.bytes = 0)),
    ] {
        let error = shop.catalog().limits(wrong).err().unwrap();
        assert!(error.message().contains(name), "{error}");
    }
}

#[tokio::test]
async fn get_skills_async_refresh_keeps_previously_returned_manifest_async() {
    let updated = "skill://unit-converter/references/updated.md";
    let shop = Shop::new(list([with(entry(), "/resources/1/uri", json!(updated))]));
    shop.next("skills/list", Ok(list([entry()])));
    let catalog = shop.catalog();
    let first = one(&catalog).await;
    let second = one(&catalog).await;
    assert!(words(&first, "references/checklist.md").await.is_some());
    assert!(words(&first, "references/updated.md").await.is_none());
    assert!(words(&second, "references/updated.md").await.is_some());
    assert!(words(&second, "references/checklist.md").await.is_none());
    assert_eq!(shop.lists(), 2);
    assert_eq!(shop.read(), [CHECKLIST, updated]);
}

#[tokio::test]
async fn get_skills_async_refresh_keeps_previously_returned_digests_and_sizes_async() {
    let new_text = format!("{TEXT}\nUpdated instructions.");
    let updated = entry_with(ROOT, &new_text);
    let checklist = file(CHECKLIST, "Updated checklist.");
    let shop = Shop::new(list([with(updated, "/resources/1", checklist)]));
    shop.next("skills/list", Ok(list([entry()])));
    let answer = new_text.clone();
    let shop = shop.reads(move |uri| {
        Ok(text(if uri == SKILL {
            &answer
        } else {
            "Updated checklist."
        }))
    });
    let catalog = shop.catalog();
    let first = one(&catalog).await;
    let second = one(&catalog).await;
    load_failure(&first).await;
    document_failure(&first, "references/checklist.md").await;
    assert_eq!(load(&second).await.unwrap(), new_text);
    let words = words(&second, "references/checklist.md").await;
    assert_eq!(words.as_deref(), Some("Updated checklist."));
}

#[tokio::test]
async fn get_skills_async_invalid_result_type_reports_actual_value_async() {
    for kind in ["", "unknown", "Complete"] {
        let shop = Shop::new(with(list([]), "/resultType", json!(kind)));
        assert_eq!(
            refused(&shop.catalog()).await,
            format!(
                "A skills/list result must have resultType 'complete'. Received resultType '{kind}'."
            )
        );
    }
}

#[tokio::test]
async fn get_skills_async_invalid_input_required_result_propagates_sdk_error_async() {
    let shop = Shop::new(json!({"resultType": "input_required"}));
    refused(&shop.catalog()).await;
    assert_eq!(shop.lists(), 1);
}

#[tokio::test]
async fn get_skills_async_single_list_request_does_not_read_resources_async() {
    for skills in [vec![], vec![entry()]] {
        let count = skills.len();
        let shop = Shop::new(list(skills));
        assert_eq!(all(&shop.catalog()).await.len(), count);
        assert_eq!(shop.fake.methods(), ["skills/list"]);
    }
}

#[tokio::test]
async fn get_skills_async_list_error_does_not_read_resources_async() {
    let shop = Shop::new(list([]));
    let error = McpError::rpc(INTERNAL, "Cannot list skills.");
    shop.next("skills/list", Err(error));
    let error = find(&shop.catalog()).await.err().unwrap();
    assert_eq!(code(&error), Some(INTERNAL));
    assert_eq!(shop.fake.methods(), ["skills/list"]);
}

#[tokio::test]
async fn get_skills_async_list_cancellation_propagates_async() {
    for is_later_page in [false, true] {
        let gate = Gate::new();
        let shop = Shop::new(list([]));
        if is_later_page {
            shop.next("skills/list", Ok(page(vec![entry()], "next")));
        }
        let door = gate.clone();
        let fake = shop.fake.clone().on_async("skills/list", move |_| {
            let door = door.clone();
            async move {
                door.pass().await;
                Ok(list([entry()]))
            }
        });
        let catalog = Arc::new(shop.catalog());
        let search = tokio::spawn({
            let catalog = Arc::clone(&catalog);
            async move { find(&*catalog).await.map(|skills| skills.len()) }
        });
        gate.arrival().await;
        search.abort();
        assert!(search.await.unwrap_err().is_cancelled());
        let calls = usize::from(is_later_page) + 1;
        assert_eq!(fake.count("skills/list"), calls);
        // Nothing of the search that ended is kept.
        gate.open();
        assert_eq!(all(&*catalog).await.len(), 1);
        assert_eq!(fake.count("skills/list"), calls + 1);
    }
}

#[tokio::test]
async fn get_skills_async_no_declaration_returns_empty_without_requests_async() {
    let shop = Shop::new(list([entry()]));
    shop.fake.change_facts(|facts| facts.skills = false);
    assert!(all(&shop.catalog()).await.is_empty());
    let small = limited(&shop, |limits| limits.bytes = 1);
    assert!(all(&small).await.is_empty());
    assert!(shop.fake.methods().is_empty());
}

#[tokio::test]
async fn get_skills_async_declared_but_missing_list_does_not_read_resources_async() {
    let shop = Shop::new(list([]));
    let error = McpError::rpc(-32601, "Method not found");
    shop.next("skills/list", Err(error));
    let error = find(&shop.catalog()).await.err().unwrap();
    assert_eq!(code(&error), Some(-32601));
    assert!(shop.read().is_empty());
}

#[tokio::test]
async fn get_skills_async_empty_or_dynamic_list_does_not_read_resources_async() {
    for skills in [vec![], vec![dynamic()]] {
        let count = skills.len();
        let shop = Shop::new(list(skills));
        assert_eq!(all(&shop.catalog()).await.len(), count);
        assert!(shop.read().is_empty());
    }
}

#[tokio::test]
async fn get_skills_async_duplicate_uri_returns_all_entries_without_warnings_async() {
    for is_conflicting in [false, true] {
        let (recorder, _guard) = Recorder::start();
        let (mut second, mut third) = (entry(), entry());
        if is_conflicting {
            let changed = json!("skill://unit-converter/references/changed.md");
            second = with(second, "/resources/1/uri", changed.clone());
            second = with(second, "/frontmatter/description", json!("Changed."));
            third = with(third, "/resources/1/uri", changed);
            third = with(third, "/frontmatter/description", json!("Another."));
        }
        let shop = Shop::new(list([entry(), second, third]));
        let skills = all(&shop.catalog()).await;
        let texts: Vec<_> = skills
            .iter()
            .map(|skill| skill.frontmatter().description())
            .collect();
        let expected = if is_conflicting {
            ["Convert units.", "Changed.", "Another."]
        } else {
            ["Convert units."; 3]
        };
        assert_eq!(texts, expected);
        assert!(words(&skills[0], "references/changed.md").await.is_none());
        assert_eq!(recorder.warnings(), Vec::<String>::new());
    }
}

#[tokio::test]
async fn get_content_async_same_uri_on_different_servers_reads_from_each_origin_async() {
    let shops = ["First server.", "Second server."].map(|name| {
        let content = format!("{TEXT}\n{name}");
        let listed = entry_with(ROOT, &content);
        let shop = Shop::with(listed).reads({
            let content = content.clone();
            move |_| Ok(text(&content))
        });
        (shop, content)
    });
    for (shop, content) in &shops {
        assert_eq!(load(&shop.skill().await).await.unwrap(), *content);
    }
}
