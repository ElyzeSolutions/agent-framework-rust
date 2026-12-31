//! How long the list is good.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_mcp::McpError;
use serde_json::{Value, json};

use crate::kit::{
    INTERNAL, OTHER_ROOT, Shop, all, entry, entry_at, find, list, list_for, one, search, settle,
    soon, with, without,
};
use crate::support::gate::Gate;

fn page(ttl: impl Into<Value>, skills: Vec<Value>, next: &str) -> Value {
    with(list_for(ttl, skills), "/nextCursor", json!(next))
}

/// The cursors of all requests for a page. The first page has none.
fn cursors(shop: &Shop) -> Vec<String> {
    let seen = shop.fake.seen("skills/list").into_iter();
    seen.map(|seen| {
        let cursor = seen.params.get("cursor");
        cursor.map_or_else(String::new, |cursor| cursor.as_str().unwrap().to_owned())
    })
    .collect()
}

#[tokio::test]
async fn get_skills_async_positive_ttl_reuses_catalog_until_exact_expiration_async() {
    for skills in [vec![], vec![entry()]] {
        let shop = Shop::new(list_for(2000, skills.clone()));
        shop.next("skills/list", Ok(list_for(1000, skills.clone())));
        let catalog = shop.catalog();
        all(&catalog).await;
        shop.wait(999);
        assert_eq!(all(&catalog).await.len(), skills.len());
        assert_eq!(shop.lists(), 1);
        shop.wait(1);
        all(&catalog).await;
        assert_eq!(shop.lists(), 2);
        shop.wait(1999);
        all(&catalog).await;
        assert_eq!(shop.lists(), 2);
        shop.wait(1);
        all(&catalog).await;
        assert_eq!(shop.lists(), 3);
    }
}

#[tokio::test]
async fn get_skills_async_missing_null_or_nonpositive_ttl_refetches_on_every_access_async() {
    for listing in [
        list([entry()]),
        with(list([entry()]), "/ttlMs", Value::Null),
        list_for(0, [entry()]),
        list_for(-1, [entry()]),
        list_for(i64::MIN, [entry()]),
    ] {
        let shop = Shop::new(listing);
        let catalog = shop.catalog();
        one(&catalog).await;
        one(&catalog).await;
        assert_eq!(shop.lists(), 2);
    }
}

#[tokio::test]
async fn get_skills_async_extremely_large_ttl_does_not_overflow_freshness_calculation_async() {
    for has_pages in [false, true] {
        let shop = Shop::new(list_for(i64::MAX, [entry()]));
        if has_pages {
            shop.next("skills/list", Ok(page(i64::MAX, vec![entry()], "next")));
        }
        let catalog = shop.catalog();
        all(&catalog).await;
        shop.clock.advance(Duration::from_hours(365 * 24));
        all(&catalog).await;
        assert_eq!(shop.lists(), usize::from(has_pages) + 1);
    }
}

#[tokio::test]
async fn get_skills_async_paginated_ttl_expires_when_any_page_expires_async() {
    for (ttls, remaining) in [
        ([1000, 5000, 5000], 600),
        ([5000, 1000, 5000], 800),
        ([5000, 5000, 1000], 1000),
        ([1000, 900, 800], 600),
    ] {
        let shop = Shop::new(Value::Null);
        let clock = shop.clock.clone();
        let shop = shop.on("skills/list", move |params| {
            let step = || clock.advance(Duration::from_millis(200));
            let at = |root: &str| vec![entry_at(&format!("skill://{root}/unit-converter/"))];
            Ok(match params["cursor"].as_str() {
                None => page(ttls[0], at("first"), "second"),
                Some("second") => {
                    step();
                    page(ttls[1], at("second"), "third")
                }
                Some(_) => {
                    step();
                    list_for(ttls[2], at("third"))
                }
            })
        });
        let catalog = shop.catalog();
        all(&catalog).await;
        shop.wait(remaining - 1);
        assert_eq!(all(&catalog).await.len(), 3);
        assert_eq!(shop.lists(), 3);
        shop.wait(1);
        all(&catalog).await;
        assert_eq!(
            cursors(&shop),
            ["", "second", "third", "", "second", "third"]
        );
    }
}

#[tokio::test]
async fn get_skills_async_stale_empty_page_prevents_caching_whole_catalog_async() {
    for ttl in [Value::Null, json!(0), json!(-1)] {
        for is_first_empty in [false, true] {
            let ttl = ttl.clone();
            let shop = Shop::new(Value::Null).on("skills/list", move |params| {
                let is_first = params["cursor"].is_null();
                let answer = if is_first == is_first_empty {
                    list_for(ttl.clone(), [])
                } else {
                    list_for(1000, [entry()])
                };
                Ok(if is_first {
                    with(answer, "/nextCursor", json!("next"))
                } else {
                    answer
                })
            });
            let catalog = shop.catalog();
            one(&catalog).await;
            one(&catalog).await;
            assert_eq!(shop.lists(), 4);
        }
    }
}

#[tokio::test]
async fn get_skills_async_page_expires_during_pagination_does_not_restart_its_clock_async() {
    let shop = Shop::new(Value::Null);
    let clock = shop.clock.clone();
    let shop = shop.on("skills/list", move |params| {
        if params["cursor"].is_null() {
            return Ok(page(1000, vec![], "next"));
        }
        clock.advance(Duration::from_secs(2));
        Ok(list_for(1000, []))
    });
    let catalog = shop.catalog();
    all(&catalog).await;
    all(&catalog).await;
    assert_eq!(shop.lists(), 4);
}

#[tokio::test]
async fn get_skills_async_slow_request_ttl_starts_at_response_receipt_async() {
    let shop = Shop::new(Value::Null);
    let clock = shop.clock.clone();
    let shop = shop.on("skills/list", move |_| {
        clock.advance(Duration::from_secs(2));
        Ok(list_for(1000, []))
    });
    let catalog = shop.catalog();
    all(&catalog).await;
    all(&catalog).await;
    assert_eq!(shop.lists(), 1);
}

/// A server whose request with this number waits at the door.
fn slow(ttl: i64, number: usize) -> (Shop, Gate) {
    let (gate, count) = (Gate::new(), Arc::new(AtomicUsize::new(0)));
    let door = gate.clone();
    let shop = Shop::new(Value::Null);
    drop(shop.fake.clone().on_async("skills/list", move |_| {
        let is_slow = count.fetch_add(1, Ordering::SeqCst) + 1 == number;
        let door = door.clone();
        async move {
            if is_slow {
                door.pass().await;
            }
            Ok(list_for(ttl, [entry()]))
        }
    }));
    (shop, gate)
}

#[tokio::test]
async fn get_skills_async_concurrent_calls_share_successful_fresh_discovery_async() {
    for is_refresh in [false, true] {
        let (shop, gate) = slow(1000, usize::from(is_refresh) + 1);
        let catalog = Arc::new(shop.catalog());
        if is_refresh {
            one(&*catalog).await;
            shop.wait(1000);
        }
        let searches: Vec<_> = (0..8).map(|_| search(&catalog)).collect();
        gate.arrival().await;
        settle().await;
        gate.open();
        for search in searches {
            assert_eq!(soon(search).await.unwrap().unwrap().len(), 1);
        }
        assert_eq!(shop.lists(), usize::from(is_refresh) + 1);
    }
}

#[tokio::test]
async fn get_skills_async_concurrent_calls_zero_ttl_does_not_share_stale_catalog_async() {
    let (shop, gate) = slow(0, 1);
    let catalog = Arc::new(shop.catalog());
    let searches: Vec<_> = (0..8).map(|_| search(&catalog)).collect();
    gate.arrival().await;
    settle().await;
    assert_eq!(shop.lists(), 1);
    gate.open();
    for search in searches {
        soon(search).await.unwrap().unwrap();
    }
    assert_eq!(shop.lists(), 8);
}

#[tokio::test]
async fn get_skills_async_canceled_waiter_does_not_cancel_shared_discovery_async() {
    let (shop, gate) = slow(1000, 1);
    let catalog = Arc::new(shop.catalog());
    let first = search(&catalog);
    gate.arrival().await;
    let waiter = search(&catalog);
    settle().await;
    waiter.abort();
    assert!(waiter.await.err().unwrap().is_cancelled());
    gate.open();
    assert_eq!(soon(first).await.unwrap().unwrap().len(), 1);
    one(&*catalog).await;
    assert_eq!(shop.lists(), 1);
}

#[tokio::test]
async fn get_skills_async_canceled_initiator_waiter_retries_discovery_async() {
    let (shop, gate) = slow(1000, 1);
    let catalog = Arc::new(shop.catalog());
    let first = search(&catalog);
    gate.arrival().await;
    let waiter = search(&catalog);
    settle().await;
    first.abort();
    assert_eq!(soon(waiter).await.unwrap().unwrap().len(), 1);
    one(&*catalog).await;
    assert_eq!(shop.lists(), 2);
}

#[tokio::test]
async fn get_skills_async_failed_refresh_propagates_and_retries_without_serving_stale_catalog_async()
 {
    let bad_file = with(entry(), "/resources/0/digest", json!("invalid"));
    for failure in [
        Err(McpError::rpc(INTERNAL, "Discovery unavailable.")),
        Ok(without(list_for(1000, []), "/skills")),
        Ok(list_for(1000, [entry(), entry_at("skill://invalid-name/")])),
        Ok(list_for(1000, [entry(), bad_file])),
    ] {
        let shop = Shop::new(list_for(1000, [entry()]));
        let catalog = shop.catalog();
        one(&catalog).await;
        shop.wait(1000);
        shop.next("skills/list", failure);
        assert!(find(&catalog).await.is_err());
        one(&catalog).await;
        assert_eq!(shop.lists(), 3);
        one(&catalog).await;
        assert_eq!(shop.lists(), 3);
    }
}

#[tokio::test]
async fn get_skills_async_ttl_refresh_replaces_catalog_async() {
    let describe = |entry, text: &str| with(entry, "/frontmatter/description", json!(text));
    let updated = vec![
        describe(entry(), "Updated description."),
        describe(entry_at("skill://added/unit-converter/"), "Added skill."),
    ];
    for skills in [vec![], updated] {
        let shop = Shop::new(list_for(1000, skills.clone()));
        shop.next(
            "skills/list",
            Ok(list_for(1000, [entry(), entry_at(OTHER_ROOT)])),
        );
        let catalog = shop.catalog();
        let first = all(&catalog).await;
        shop.wait(1000);
        let texts = |skills: &crate::kit::Skills| -> Vec<String> {
            let texts = skills.iter().map(|skill| skill.frontmatter().description());
            texts.map(str::to_owned).collect()
        };
        let refreshed = texts(&all(&catalog).await);
        assert_eq!(texts(&first), ["Convert units."; 2]);
        if skills.is_empty() {
            assert!(refreshed.is_empty());
        } else {
            assert_eq!(refreshed, ["Updated description.", "Added skill."]);
        }
        assert_eq!(texts(&all(&catalog).await), refreshed);
        assert_eq!(shop.lists(), 2);
    }
}

#[tokio::test]
async fn get_skills_async_invalid_later_refresh_page_does_not_cache_partial_catalog_async() {
    let shop = Shop::new(Value::Null).on("skills/list", |params| {
        Ok(if params["cursor"].is_null() {
            page(1000, vec![entry()], "next")
        } else {
            list_for(1000, [])
        })
    });
    let catalog = shop.catalog();
    one(&catalog).await;
    shop.wait(1000);
    shop.next("skills/list", Ok(page(1000, vec![entry()], "next")));
    shop.next("skills/list", Ok(json!({"resultType": "complete"})));
    assert!(find(&catalog).await.is_err());
    one(&catalog).await;
    assert_eq!(cursors(&shop), ["", "next", "", "next", "", "next"]);
    one(&catalog).await;
    assert_eq!(shop.lists(), 6);
}
