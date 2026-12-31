//! Answers that depend on the person who asks.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_mcp::McpSkillCatalog;
use agent_framework_skills::SkillsSource as _;
use serde_json::{Value, json};

use crate::kit::{
    ICON_BYTES, Shop, Skills, TEXT, all, blob, by_person, bytes, entry, entry_with, got, list_for,
    load, load_failure, look, look_well, one, original, person, refused, search_for, settle, soon,
    text, text_for, with,
};
use crate::support::gate::Gate;
use crate::support::record::Recorder;

/// The skills that a person sees.
pub async fn skills_of(catalog: &McpSkillCatalog, name: &str) -> Skills {
    catalog.skills(&person(name)).await.unwrap()
}

fn scoped(answer: Value, scope: impl Into<Value>) -> Value {
    with(answer, "/cacheScope", scope.into())
}

fn minute() -> Shop {
    Shop::new(list_for(60_000, [entry()]))
}

/// The error must say which answer is private and what to do.
fn names_the_key(text: &str, method: &str) {
    let is_complete = [method, "private", "cache_key"]
        .iter()
        .all(|word| text.contains(word));
    assert!(is_complete, "{text}");
}

#[tokio::test]
async fn get_skills_async_private_scope_without_partition_key_fails_and_retries_whole_listing_async()
 {
    for is_first_private in [true, false] {
        let is_private = Arc::new(AtomicBool::new(true));
        let switch = Arc::clone(&is_private);
        let shop = Shop::new(Value::Null).on("skills/list", move |params| {
            let is_first = params["cursor"].is_null();
            let is_private = switch.load(Ordering::SeqCst) && (is_first_private || !is_first);
            let scope = if is_private { "private" } else { "public" };
            let answer = scoped(list_for(60_000, [entry()]), scope);
            Ok(if is_first && !is_first_private {
                with(answer, "/nextCursor", json!("last"))
            } else {
                answer
            })
        });
        let catalog = shop.catalog();
        for _ in 0..2 {
            names_the_key(&refused(&catalog).await, "skills/list");
        }
        let pages = if is_first_private { 1 } else { 2 };
        assert_eq!(shop.lists(), 2 * pages);
        is_private.store(false, Ordering::SeqCst);
        for _ in 0..2 {
            assert_eq!(all(&catalog).await.len(), pages);
        }
        assert_eq!(shop.lists(), 3 * pages);
    }
}

#[tokio::test]
async fn get_skills_async_public_listing_with_private_resource_without_partition_key_throws_without_caching_async()
 {
    for is_text in [true, false] {
        for was_public in [false, true] {
            let is_private = Arc::new(AtomicBool::new(!was_public));
            let switch = Arc::clone(&is_private);
            let shop = minute().reads(move |uri| {
                let is_private = switch.load(Ordering::SeqCst);
                let scope = if is_private { "private" } else { "public" };
                Ok(scoped(text_for(1000, original(uri)), scope))
            });
            let catalog = shop.catalog();
            let skill = one(&catalog).await;
            if was_public {
                look_well(&skill, is_text).await;
                shop.wait(1000);
                is_private.store(true, Ordering::SeqCst);
            }
            for _ in 0..2 {
                let error = look(&skill, is_text).await.unwrap_err();
                names_the_key(error.message(), "resources/read");
                one(&catalog).await;
            }
            is_private.store(false, Ordering::SeqCst);
            look_well(&skill, is_text).await;
            look_well(&skill, is_text).await;
            assert_eq!(shop.read().len(), usize::from(was_public) + 3);
            assert_eq!((shop.lists(), shop.gets()), (1, 0));
        }
    }
}

#[tokio::test]
async fn get_skills_async_private_metadata_scope_requires_partition_key_async() {
    for has_key in [false, true] {
        let is_private = Arc::new(AtomicBool::new(true));
        let switch = Arc::clone(&is_private);
        let shop = minute()
            .reads(|_| Ok(text(&format!("{TEXT}\nChanged."))))
            .on("skills/get", move |_| {
                let is_private = switch.load(Ordering::SeqCst);
                let scope = if is_private { "private" } else { "public" };
                Ok(scoped(got(entry(), 60_000), scope))
            });
        let catalog = shop.catalog();
        let catalog = if has_key { by_person(catalog) } else { catalog };
        load_failure(&skills_of(&catalog, "A").await[0]).await;
        if !has_key {
            for _ in 0..2 {
                names_the_key(&refused(&catalog).await, "skills/get");
            }
            is_private.store(false, Ordering::SeqCst);
        }
        for _ in 0..2 {
            assert_eq!(skills_of(&catalog, "A").await.len(), 1);
        }
        assert_eq!(shop.gets(), if has_key { 1 } else { 3 });
    }
}

#[tokio::test]
async fn get_skills_async_shared_client_fetches_and_caches_context_specific_content_async() {
    let shop = Shop::new(Value::Null);
    let of = |name: &str| format!("{TEXT}\n{name}");
    let catalog = by_person(shop.catalog());
    for name in ["A", "B"] {
        let listed = list_for(60_000, [entry_with(crate::kit::ROOT, &of(name))]);
        shop.next("skills/list", Ok(scoped(listed, "private")));
        shop.next("resources/read", Ok(scoped(text(&of(name)), "private")));
        let skills = skills_of(&catalog, name).await;
        assert_eq!(load(&skills[0]).await.unwrap(), of(name));
    }
    let reused = skills_of(&catalog, "A").await;
    assert_eq!(load(&reused[0]).await.unwrap(), of("A"));
    assert_eq!((shop.lists(), shop.read().len()), (2, 2));
}

#[tokio::test]
async fn get_skills_async_partition_keys_separate_skills_and_all_resource_caches_async() {
    let (public, private) = (json!("public"), json!("private"));
    for (of_list, of_file) in [
        (public.clone(), private.clone()),
        (private.clone(), public.clone()),
        (public.clone(), public),
        (private.clone(), private),
        (Value::Null, Value::Null),
    ] {
        let shop = Shop::new(scoped(list_for(60_000, [entry()]), of_list)).reads(move |uri| {
            let answer = if uri.ends_with("icon.bin") {
                blob(&ICON_BYTES, "image/png")
            } else {
                text(original(uri))
            };
            Ok(scoped(answer, of_file.clone()))
        });
        let catalog = by_person(shop.catalog());
        for name in ["A", "B", "A"] {
            let skill = &skills_of(&catalog, name).await[0];
            look_well(skill, true).await;
            look_well(skill, false).await;
            assert_eq!(bytes(skill, "assets/icon.bin").await.0, ICON_BYTES);
        }
        assert_eq!((shop.lists(), shop.read().len()), (2, 6));
    }
}

#[tokio::test]
async fn get_skills_async_partition_keys_compare_ordinally_async() {
    let shop = minute();
    let catalog = by_person(shop.catalog());
    for name in ["context", "CONTEXT", "context"] {
        skills_of(&catalog, name).await;
    }
    assert_eq!(shop.lists(), 2);
}

#[tokio::test]
async fn get_skills_async_invalid_partition_key_throws_without_requests_async() {
    for key in ["", " \t"] {
        let shop = minute();
        let catalog = by_person(shop.catalog());
        let error = catalog.skills(&person(key)).await.err().unwrap();
        assert!(error.message().contains("must not be blank"), "{error}");
        assert!(shop.fake.methods().is_empty());
    }
}

/// A catalog that waits at a door before it knows the key.
fn slow_key(shop: &Shop) -> (Arc<McpSkillCatalog>, Gate, Arc<AtomicUsize>) {
    let (gate, count) = (Gate::new(), Arc::new(AtomicUsize::new(0)));
    let (door, calls) = (gate.clone(), Arc::clone(&count));
    let catalog = shop.catalog().cache_key(move |context| {
        calls.fetch_add(1, Ordering::SeqCst);
        let (door, key) = (door.clone(), context.values.get::<String>().cloned());
        Box::pin(async move {
            door.pass().await;
            Ok(key.unwrap())
        })
    });
    (Arc::new(catalog), gate, count)
}

#[tokio::test]
async fn get_skills_async_async_partition_key_selector_awaits_key_and_reuses_partition_async() {
    let shop = minute();
    let (catalog, gate, count) = slow_key(&shop);
    let searches = [search_for(&catalog, "A"), search_for(&catalog, "A")];
    gate.arrival().await;
    gate.arrival().await;
    assert!(shop.fake.methods().is_empty());
    gate.open();
    for search in searches {
        assert_eq!(soon(search).await.unwrap().unwrap().len(), 1);
    }
    assert_eq!(skills_of(&catalog, "A").await.len(), 1);
    assert_eq!(count.load(Ordering::SeqCst), 3);
    assert_eq!(shop.lists(), 1);
}

#[tokio::test]
async fn get_skills_async_canceled_during_async_key_selection_throws_without_requests_async() {
    let shop = minute();
    let (catalog, gate, _) = slow_key(&shop);
    let search = search_for(&catalog, "A");
    gate.arrival().await;
    search.abort();
    gate.open();
    assert!(search.await.err().unwrap().is_cancelled());
    settle().await;
    assert!(shop.fake.methods().is_empty());
}

#[tokio::test]
async fn get_skills_async_partition_key_selector_error_propagates_without_requests_async() {
    let shop = minute();
    let catalog = shop.catalog().cache_key(|_| {
        let error = Error::new(ErrorKind::InvalidValue, "Who asks is not known.");
        Box::pin(std::future::ready(Err(error)))
    });
    assert_eq!(refused(&catalog).await, "Who asks is not known.");
    assert!(shop.fake.methods().is_empty());
}

#[tokio::test]
async fn get_skills_async_partition_key_selector_skipped_without_support_or_when_canceled_async() {
    let shop = minute();
    shop.fake.change_facts(|facts| facts.skills = false);
    let catalog = shop.catalog().cache_key(|_| panic!("nobody needs a key"));
    assert!(all(&catalog).await.is_empty());
}

#[tokio::test]
async fn get_skills_async_cache_partitions_keep_mismatch_fallback_and_metadata_refresh_separate_async()
 {
    let is_changed = Arc::new(AtomicBool::new(false));
    let switch = Arc::clone(&is_changed);
    let shop = minute()
        .reads(move |_| {
            let changed = format!("{TEXT}\nChanged.");
            let is_changed = switch.load(Ordering::SeqCst);
            Ok(text_for(1000, if is_changed { &changed } else { TEXT }))
        })
        .on("skills/get", |_| Ok(got(entry(), 1000)));
    let catalog = by_person(shop.catalog());
    let first = skills_of(&catalog, "A").await;
    look_well(&first[0], true).await;
    let second = skills_of(&catalog, "B").await;
    shop.wait(1000);
    is_changed.store(true, Ordering::SeqCst);

    look_well(&first[0], true).await;
    skills_of(&catalog, "A").await;
    skills_of(&catalog, "B").await;
    assert_eq!((shop.gets(), shop.read().len()), (1, 2));

    shop.wait(1000);
    look_well(&first[0], true).await;
    skills_of(&catalog, "A").await;
    skills_of(&catalog, "B").await;
    load_failure(&second[0]).await;
    assert_eq!((shop.gets(), shop.read().len()), (2, 3));
}

#[tokio::test]
async fn get_skills_async_conflicting_page_scopes_fails_and_retries_whole_listing_async() {
    let (public, private) = (json!("public"), json!("private"));
    // The page in the middle does not say its scope, so it is public.
    for (first, last, calls) in [
        (public.clone(), private.clone(), 3),
        (private.clone(), public, 2),
        (Value::Null, private.clone(), 3),
        (private, Value::Null, 2),
    ] {
        let shop = Shop::new(Value::Null).on("skills/list", move |params| {
            let page = |scope: &Value, next: &str| {
                let page = scoped(list_for(60_000, []), scope.clone());
                with(page, "/nextCursor", json!(next))
            };
            Ok(match params["cursor"].as_str() {
                None => page(&first, "middle"),
                Some("middle") => with(list_for(60_000, []), "/nextCursor", json!("last")),
                Some(_) => scoped(list_for(60_000, []), last.clone()),
            })
        });
        let catalog = by_person(shop.catalog());
        for _ in 0..2 {
            let error = catalog.skills(&person("A")).await.err().unwrap();
            assert!(error.message().contains("cacheScope"), "{error}");
        }
        assert_eq!(shop.lists(), 2 * calls);
    }
}

#[tokio::test]
async fn get_skills_async_public_and_omitted_page_scopes_accepts_listing_async() {
    let shop = Shop::new(scoped(list_for(60_000, []), "public"));
    let next = |page, next: &str| with(page, "/nextCursor", json!(next));
    let first = scoped(list_for(60_000, []), "public");
    shop.next("skills/list", Ok(next(first, "2")));
    shop.next("skills/list", Ok(next(list_for(60_000, []), "3")));
    let catalog = shop.catalog();
    assert!(all(&catalog).await.is_empty());
    assert!(all(&catalog).await.is_empty());
    assert_eq!(shop.lists(), 3);
}

#[tokio::test]
async fn get_skills_async_unspecified_scope_defaults_to_public_and_logs_diagnostics_without_partition_key_async()
 {
    for method in ["skills/list", "skills/get", "resources/read"] {
        for is_missing in [false, true] {
            let (recorder, _guard) = Recorder::start();
            let answer = move |this: &str, answer: Value| {
                let mut answer = scoped(answer, "private");
                if this == method {
                    answer["cacheScope"] = Value::Null;
                    if is_missing {
                        answer.as_object_mut().unwrap().remove("cacheScope");
                    }
                }
                Ok(answer)
            };
            let content = if method == "skills/get" {
                format!("{TEXT}\nChanged.")
            } else {
                TEXT.to_owned()
            };
            let listed = list_for(60_000, [entry()]);
            let shop = Shop::new(Value::Null)
                .on("skills/list", move |_| {
                    answer("skills/list", listed.clone())
                })
                .on("skills/get", move |_| {
                    answer("skills/get", got(entry(), 60_000))
                })
                .on("resources/read", move |_| {
                    answer("resources/read", text(&content))
                });
            let catalog = by_person(shop.catalog());
            let skills = skills_of(&catalog, "do-not-log-this-key").await;
            if method == "skills/get" {
                load_failure(&skills[0]).await;
                skills_of(&catalog, "do-not-log-this-key").await;
            } else {
                look_well(&skills[0], true).await;
            }
            let lines = recorder.lines(tracing::Level::DEBUG).join("\n");
            let expected = format!("The {method} answer of an MCP server does not say");
            assert_eq!(lines.matches(&expected).count(), 1, "{lines}");
            assert!(!recorder.everything().contains("do-not-log-this-key"));
        }
    }
}
