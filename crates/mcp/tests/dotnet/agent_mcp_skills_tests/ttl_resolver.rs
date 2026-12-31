//! A program that chooses how long an answer is good.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_mcp::McpSkillCatalog;
use agent_framework_testkit::ManualClock;
use serde_json::{Value, json};

use crate::kit::{
    ICON_BYTES, Shop, TEXT, aged, all, blob, bytes, entry, got, list_for, load_failure, look_well,
    one, text, text_for, with, without,
};

/// The time of the server, and the time that the program chooses instead.
const CASES: [(Option<i64>, u64); 6] = [
    (None, 2000),
    (Some(-1), 2000),
    (Some(0), 2000),
    (Some(1000), 2000),
    (Some(5000), 2000),
    (Some(5000), 0),
];

type Inputs = Arc<Mutex<Vec<Option<Duration>>>>;

/// Uses this time for each answer, but not for one that is good for a minute.
fn chosen(catalog: McpSkillCatalog, millis: u64) -> (McpSkillCatalog, Inputs) {
    let inputs = Inputs::default();
    let seen = Arc::clone(&inputs);
    let catalog = catalog.ttl(move |server| {
        seen.lock().unwrap().push(server);
        match server {
            Some(time) if time == Duration::from_secs(60) => time,
            _ => Duration::from_millis(millis),
        }
    });
    (catalog, inputs)
}

/// What the program sees. A negative time has the same meaning as zero.
fn seen(server: Option<i64>) -> Option<Duration> {
    server.map(|millis| Duration::from_millis(u64::try_from(millis).unwrap_or(0)))
}

const MINUTE: Option<Duration> = Some(Duration::from_secs(60));

#[tokio::test]
async fn get_skills_async_ttl_resolver_overrides_server_ttl_async() {
    for (server, millis) in CASES {
        let shop = Shop::new(list_for(server, [entry()]));
        let (catalog, inputs) = chosen(shop.catalog(), millis);
        one(&catalog).await;
        if millis > 0 {
            shop.wait(millis - 1);
            one(&catalog).await;
            assert_eq!(shop.lists(), 1);
            shop.wait(1);
        }
        one(&catalog).await;
        assert_eq!(shop.lists(), 2);
        assert_eq!(*inputs.lock().unwrap(), [seen(server); 2]);
    }
}

#[tokio::test]
async fn read_resource_ttl_resolver_overrides_server_ttl_async() {
    for kind in ["instructions", "text", "binary"] {
        for (server, millis) in CASES {
            let shop = Shop::new(list_for(60_000, [entry()])).reads(move |uri| {
                let answer = match kind {
                    "binary" => without(blob(&ICON_BYTES, "image/png"), "/ttlMs"),
                    _ => text_for(Value::Null, crate::kit::original(uri)),
                };
                Ok(aged(answer, server))
            });
            let (catalog, inputs) = chosen(shop.catalog(), millis);
            let skill = one(&catalog).await;
            let read = async || {
                if kind == "binary" {
                    assert_eq!(bytes(&skill, "assets/icon.bin").await.0, ICON_BYTES);
                } else {
                    look_well(&skill, kind == "instructions").await;
                }
            };
            read().await;
            if millis > 0 {
                shop.wait(millis - 1);
                read().await;
                assert_eq!(shop.read().len(), 1);
                shop.wait(1);
            }
            read().await;
            assert_eq!(shop.read().len(), 2);
            let expected = [MINUTE, seen(server), seen(server)];
            assert_eq!(*inputs.lock().unwrap(), expected);
        }
    }
}

#[tokio::test]
async fn get_skills_async_ttl_resolver_preserves_earliest_page_expiration_async() {
    for skills in [vec![], vec![entry()]] {
        let shop = Shop::new(Value::Null);
        let clock = shop.clock.clone();
        let shop = shop.on("skills/list", move |params| {
            let next = |answer, next: &str| with(answer, "/nextCursor", json!(next));
            let cursor = params["cursor"].as_str();
            if cursor.is_some() {
                clock.advance(Duration::from_millis(200));
            }
            Ok(match cursor {
                None => next(list_for(Value::Null, skills.clone()), "second"),
                Some("second") => next(list_for(0, []), "third"),
                Some(_) => list_for(5000, []),
            })
        });
        let catalog = shop.catalog().ttl(|server| {
            Duration::from_millis(match server {
                None => 1000,
                Some(Duration::ZERO) => 900,
                Some(_) => 800,
            })
        });
        all(&catalog).await;
        shop.wait(599);
        all(&catalog).await;
        assert_eq!(shop.lists(), 3);
        shop.wait(1);
        all(&catalog).await;
        assert_eq!(shop.lists(), 6);
    }
}

/// Uses the time of the server. When there is none, it thinks for 300 milliseconds and says one second.
fn slow(clock: ManualClock) -> impl Fn(Option<Duration>) -> Duration + Send + Sync + 'static {
    move |server| {
        server.unwrap_or_else(|| {
            clock.advance(Duration::from_millis(300));
            Duration::from_secs(1)
        })
    }
}

#[tokio::test]
async fn ttl_resolver_execution_time_consumes_lifetime_async() {
    for is_file in [false, true] {
        let ttl = if is_file { json!(60_000) } else { Value::Null };
        let shop = Shop::new(list_for(ttl, [entry()])).reads(|_| Ok(text_for(Value::Null, TEXT)));
        let catalog = shop.catalog().ttl(slow(shop.clock.clone()));
        let skill = one(&catalog).await;
        let access = async || {
            if is_file {
                look_well(&skill, true).await;
            } else {
                one(&catalog).await;
            }
        };
        if is_file {
            access().await;
        }
        let calls = shop.fake.methods().len();
        shop.wait(699);
        access().await;
        assert_eq!(shop.fake.methods().len(), calls);
        shop.wait(1);
        access().await;
        assert_eq!(shop.fake.methods().len(), calls + 1);
    }
}

#[tokio::test]
async fn get_skills_async_ttl_resolver_is_captured_and_reevaluated_on_fetch_async() {
    let shop = Shop::new(list_for(Value::Null, [entry()]));
    let calls = Mutex::new(0);
    let catalog = shop.catalog().ttl(move |_| {
        let mut calls = calls.lock().unwrap();
        *calls += 1;
        Duration::from_secs(*calls)
    });
    for (wait, lists) in [(0, 1), (1000, 2), (1999, 2), (1, 3)] {
        shop.wait(wait);
        one(&catalog).await;
        assert_eq!(shop.lists(), lists);
    }
}

#[tokio::test]
async fn get_skills_async_ttl_resolver_overrides_refreshed_metadata_ttl_async() {
    for (server, millis) in CASES {
        let shop = Shop::new(list_for(60_000, [entry()]))
            .reads(|_| Ok(text(&format!("{TEXT}\nChanged."))))
            .on("skills/get", move |_| Ok(got(entry(), server)));
        let (catalog, inputs) = chosen(shop.catalog(), millis);
        load_failure(&one(&catalog).await).await;
        one(&catalog).await;
        if millis > 0 {
            shop.wait(millis - 1);
            one(&catalog).await;
            assert_eq!(shop.gets(), 1);
            shop.wait(1);
        }
        one(&catalog).await;
        let expected = [MINUTE, seen(server), seen(server)];
        assert_eq!(*inputs.lock().unwrap(), expected);
        assert_eq!(
            shop.fake.methods(),
            ["skills/list", "resources/read", "skills/get", "skills/get"]
        );
    }
}

#[tokio::test]
async fn get_skills_async_ttl_resolver_maximum_duration_does_not_overflow_async() {
    let shop = Shop::new(list_for(Value::Null, [entry()]));
    let catalog = shop.catalog().ttl(|_| Duration::MAX);
    one(&catalog).await;
    shop.clock.advance(Duration::from_hours(365 * 24));
    one(&catalog).await;
    assert_eq!(shop.lists(), 1);
}
