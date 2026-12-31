//! Many calls that read the same file at the same time.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_core::types::Error;
use agent_framework_mcp::McpError;
use agent_framework_skills::Skill;
use serde_json::{Value, json};
use tokio::task::JoinHandle;

use crate::kit::{
    INTERNAL, SKILL, Shop, TEXT, all, code, difference, entry, entry_at, list_for, look, look_well,
    original, other_version, place, settle, soon, text_for,
};
use crate::support::gate::Gate;

/// A server whose read with this number waits at the door.
fn slow(
    shop: &Shop,
    number: usize,
    answer: impl Fn(&str, usize) -> Value + Send + Sync + 'static,
) -> Gate {
    let (gate, reads) = (Gate::new(), AtomicUsize::new(0));
    let (door, answer) = (gate.clone(), Arc::new(answer));
    drop(shop.fake.clone().on_async("resources/read", move |params| {
        let read = reads.fetch_add(1, Ordering::SeqCst) + 1;
        let (door, answer) = (door.clone(), Arc::clone(&answer));
        async move {
            if read == number {
                door.pass().await;
            }
            Ok(answer(params["uri"].as_str().unwrap(), read))
        }
    }));
    gate
}

fn second(uri: &str) -> Value {
    text_for(1000, original(uri))
}

/// Reads in its own task.
fn reading(skill: &Arc<dyn Skill>, is_text: bool) -> JoinHandle<Result<String, Error>> {
    let skill = Arc::clone(skill);
    tokio::spawn(async move { look(&skill, is_text).await })
}

async fn is_well(reading: JoinHandle<Result<String, Error>>, is_text: bool) {
    let text = soon(reading).await.unwrap().unwrap();
    assert_eq!(text, original(place(is_text)));
}

#[tokio::test]
async fn read_resource_failed_read_propagates_and_releases_waiter_async() {
    for is_known in [false, true] {
        for is_stopped in [false, true] {
            let shop = Shop::with(entry());
            let (gate, reads) = (Gate::new(), AtomicUsize::new(0));
            let door = gate.clone();
            drop(shop.fake.clone().on_async("resources/read", move |_| {
                let is_slow = reads.fetch_add(1, Ordering::SeqCst) == usize::from(is_known);
                let door = door.clone();
                async move {
                    if is_slow {
                        door.pass().await;
                        return Err(McpError::rpc(INTERNAL, "The read failed."));
                    }
                    Ok(second(SKILL))
                }
            }));
            let skill = shop.skill().await;
            if is_known {
                look_well(&skill, true).await;
                shop.wait(1000);
            }
            let active = reading(&skill, true);
            gate.arrival().await;
            let waiter = reading(&skill, true);
            settle().await;
            if is_stopped {
                active.abort();
                assert!(active.await.unwrap_err().is_cancelled());
            } else {
                gate.open();
                let error = soon(active).await.unwrap().unwrap_err();
                assert_eq!(code(&error), Some(INTERNAL));
            }
            is_well(waiter, true).await;
            look_well(&skill, true).await;
            assert_eq!(shop.read().len(), usize::from(is_known) + 2);
        }
    }
}

#[tokio::test]
async fn read_resource_concurrent_mismatches_reuse_only_previously_verified_content_async() {
    for is_text in [true, false] {
        for is_longer in [false, true] {
            for is_known in [false, true] {
                mismatches(is_text, is_longer, is_known).await;
            }
        }
    }
}

async fn mismatches(is_text: bool, is_longer: bool, is_known: bool) {
    let old = original(place(is_text));
    let new = other_version(old, is_longer);
    let shop = Shop::with(entry());
    let is_changed = Arc::new(AtomicBool::new(false));
    let switch = Arc::clone(&is_changed);
    let gate = slow(&shop, usize::from(is_known) + 1, move |_, read| {
        let is_changed = switch.load(Ordering::SeqCst);
        let ttl = if read == 1 { 1000 } else { 2000 };
        text_for(ttl, if is_changed { &new } else { old })
    });
    let skill = shop.skill().await;
    if is_known {
        look_well(&skill, is_text).await;
        shop.wait(1000);
    }
    is_changed.store(true, Ordering::SeqCst);
    let readings: Vec<_> = (0..8).map(|_| reading(&skill, is_text)).collect();
    gate.arrival().await;
    settle().await;
    gate.open();
    for reading in readings {
        if is_known {
            is_well(reading, is_text).await;
            continue;
        }
        let error = soon(reading).await.unwrap().unwrap_err();
        assert!(error.message().contains(difference(is_longer)), "{error}");
    }
    assert_eq!(shop.read().len(), if is_known { 2 } else { 8 });
    is_changed.store(false, Ordering::SeqCst);
    shop.clock.advance(Duration::from_mins(20));
    look_well(&skill, is_text).await;
    assert_eq!(shop.read().len(), if is_known { 2 } else { 9 });
}

#[tokio::test]
async fn read_resource_integrity_failure_does_not_block_other_resources_async() {
    for is_text in [true, false] {
        let wrong = place(is_text);
        let shop = Shop::with(entry()).reads(move |uri| {
            let text = if uri == wrong {
                "Changed."
            } else {
                original(uri)
            };
            Ok(text_for(1000, text))
        });
        let skill = shop.skill().await;
        for _ in 0..2 {
            look(&skill, is_text).await.unwrap_err();
            look_well(&skill, !is_text).await;
        }
        assert_eq!(shop.read().len(), 3);
    }
}

#[tokio::test]
async fn read_resource_concurrent_refetches_reuse_only_fresh_results_async() {
    for is_text in [true, false] {
        for (ttl, reads) in [
            (Value::Null, 8),
            (json!(0), 8),
            (json!(-1), 8),
            (json!(1000), 1),
        ] {
            let shop = Shop::with(entry());
            let gate = slow(&shop, 2, move |uri, read| {
                let ttl = if read == 1 { json!(1000) } else { ttl.clone() };
                text_for(ttl, original(uri))
            });
            let skill = shop.skill().await;
            look_well(&skill, is_text).await;
            shop.wait(1000);
            let readings: Vec<_> = (0..8).map(|_| reading(&skill, is_text)).collect();
            gate.arrival().await;
            settle().await;
            gate.open();
            for reading in readings {
                is_well(reading, is_text).await;
            }
            assert_eq!(shop.read().len(), reads + 1);
        }
    }
}

#[tokio::test]
async fn read_resource_other_skill_has_content_does_not_use_it_on_mismatch_async() {
    for is_longer in [false, true] {
        let shop =
            Shop::with(entry()).reads(move |_| Ok(text_for(1000, &other_version(TEXT, is_longer))));
        shop.next("resources/read", Ok(text_for(1000, TEXT)));
        let (first, other) = (shop.skill().await, shop.skill().await);
        look_well(&first, true).await;
        let error = look(&other, true).await.unwrap_err();
        assert!(error.message().contains(difference(is_longer)), "{error}");
        look_well(&first, true).await;
        assert_eq!(shop.read().len(), 2);
    }
}

#[tokio::test]
async fn read_resource_independent_reads_do_not_share_read_gates_async() {
    for is_other_skill in [false, true] {
        let skills = [entry(), entry_at("skill://other/unit-converter/")];
        let shop = Shop::new(list_for(60_000, skills));
        let gate = slow(&shop, 1, |uri, _| second(uri));
        let skills = all(&shop.catalog()).await;
        let other = &skills[usize::from(is_other_skill)];
        let active = reading(&skills[0], true);
        gate.arrival().await;
        soon(look_well(other, is_other_skill)).await;
        assert!(!active.is_finished());
        gate.open();
        is_well(active, true).await;
        look_well(&skills[0], true).await;
        look_well(other, is_other_skill).await;
        assert_eq!(shop.read().len(), 2);
    }
}

#[tokio::test]
async fn read_resource_canceled_waiter_does_not_cancel_active_read_async() {
    for is_known in [false, true] {
        let shop = Shop::with(entry());
        let gate = slow(&shop, usize::from(is_known) + 1, |uri, _| second(uri));
        let skill = shop.skill().await;
        if is_known {
            look_well(&skill, true).await;
            shop.wait(1000);
        }
        let active = reading(&skill, true);
        gate.arrival().await;
        let waiter = reading(&skill, true);
        settle().await;
        waiter.abort();
        assert!(waiter.await.unwrap_err().is_cancelled());
        assert!(!active.is_finished());
        gate.open();
        is_well(active, true).await;
        look_well(&skill, true).await;
        assert_eq!(shop.read().len(), usize::from(is_known) + 1);
    }
}

#[tokio::test]
async fn read_resource_canceled_waiters_preserve_read_order_async() {
    for is_text in [true, false] {
        for stops_first in [true, false] {
            for ttl in [1000, 0] {
                let shop = Shop::with(entry());
                let gate = slow(&shop, 1, move |uri, _| text_for(ttl, original(uri)));
                let skill = shop.skill().await;
                let active = reading(&skill, is_text);
                gate.arrival().await;
                let stopped: Vec<_> = (0..3).map(|_| reading(&skill, is_text)).collect();
                settle().await;
                let stop = || stopped.iter().for_each(JoinHandle::abort);
                if stops_first {
                    stop();
                }
                let next = reading(&skill, is_text);
                settle().await;
                stop();
                for waiter in stopped {
                    assert!(soon(waiter).await.unwrap_err().is_cancelled());
                }
                assert!(!active.is_finished() && !next.is_finished());
                assert_eq!(shop.read().len(), 1);
                gate.open();
                is_well(active, is_text).await;
                is_well(next, is_text).await;
                assert_eq!(shop.read().len(), if ttl > 0 { 1 } else { 2 });
            }
        }
    }
}
