//! How long a file is good.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::ToolContext;
use serde_json::{Value, json};

use crate::kit::{
    CHECKLIST, ICON_BYTES, SKILL, Shop, TEXT, aged, blob, bytes, data, difference, document, entry,
    look_well, one, original, other_version, place, settle, soon, text_for, with_checklist,
    without, words,
};
use crate::support::gate::Gate;
use crate::support::record::Recorder;

#[tokio::test]
async fn read_resource_expired_ttl_refetches_against_original_manifest_async() {
    for is_text in [true, false] {
        for ttl in [json!(1000), Value::Null, json!(0), json!(-1)] {
            let is_kept = ttl == 1000;
            let shop =
                Shop::with(entry()).reads(move |uri| Ok(text_for(ttl.clone(), original(uri))));
            let skill = shop.skill().await;
            look_well(&skill, is_text).await;
            if is_kept {
                shop.wait(999);
                look_well(&skill, is_text).await;
                assert_eq!(shop.read().len(), 1);
                shop.wait(1);
            }
            look_well(&skill, is_text).await;
            assert_eq!(shop.read().len(), 2);
            look_well(&skill, is_text).await;
            assert_eq!(shop.read().len(), if is_kept { 2 } else { 3 });
        }
    }
}

/// A picture that is good for a second.
fn picture(bytes: &[u8]) -> Value {
    aged(without(blob(bytes, "image/png"), "/ttlMs"), 1000)
}

#[tokio::test]
async fn get_resource_async_expired_binary_content_refetches_and_preserves_returned_resource_async()
{
    let shop = Shop::with(entry()).reads(|_| Ok(picture(&ICON_BYTES)));
    let skill = shop.skill().await;
    let name = "assets/icon.bin";
    let first = skill.resource(name).await.unwrap().unwrap();
    shop.wait(1000);
    let expected = (ICON_BYTES.to_vec(), "image/png".to_owned());
    assert_eq!(bytes(&skill, name).await, expected);
    let retained = first.read(ToolContext::default()).await.unwrap();
    assert_eq!(data(&retained), expected);
    assert_eq!(shop.read().len(), 2);
}

#[tokio::test]
async fn read_resource_separate_ttls_refetches_only_expired_resource_async() {
    let shop = Shop::with(entry()).reads(|uri| {
        let ttl = if uri == SKILL { 1000 } else { 3000 };
        Ok(text_for(ttl, original(uri)))
    });
    let skill = shop.skill().await;
    look_well(&skill, true).await;
    look_well(&skill, false).await;
    shop.wait(1000);
    look_well(&skill, false).await;
    look_well(&skill, true).await;
    assert_eq!(shop.read(), [SKILL, CHECKLIST, SKILL]);
}

#[tokio::test]
async fn read_resource_slow_request_does_not_consume_ttl_async() {
    let shop = Shop::with(entry());
    let clock = shop.clock.clone();
    let shop = shop.reads(move |_| {
        clock.advance(Duration::from_secs(2));
        Ok(text_for(1000, TEXT))
    });
    let skill = shop.skill().await;
    for (wait, reads) in [(0, 1), (999, 1), (1, 2)] {
        shop.wait(wait);
        look_well(&skill, true).await;
        assert_eq!(shop.read().len(), reads);
    }
}

#[tokio::test]
async fn get_content_async_post_response_processing_time_consumes_resource_ttl_async() {
    for millis in [500, 1000, 1500] {
        let shop = Shop::with(entry()).reads(|_| Ok(text_for(1000, TEXT)));
        let clock = shop.clock.clone();
        let catalog = shop.catalog().ttl(move |server| {
            clock.advance(Duration::from_millis(millis));
            server.unwrap_or_default()
        });
        let skill = one(&catalog).await;
        look_well(&skill, true).await;
        assert_eq!(shop.read().len(), 1);
        if millis < 1000 {
            shop.wait(999 - millis);
            look_well(&skill, true).await;
            assert_eq!(shop.read().len(), 1);
            shop.wait(1);
        }
        look_well(&skill, true).await;
        assert_eq!(shop.read().len(), 2);
    }
}

#[tokio::test]
async fn read_resource_concurrent_lookups_share_fresh_fetch_async() {
    for is_text in [true, false] {
        for is_old in [false, true] {
            let shop = Shop::with(entry());
            let gate = Gate::new();
            let door = gate.clone();
            let skill = shop.skill().await;
            if is_old {
                look_well(&skill, is_text).await;
                shop.wait(60_000);
            }
            drop(shop.fake.clone().on_async("resources/read", move |params| {
                let door = door.clone();
                async move {
                    door.pass().await;
                    let uri = params["uri"].as_str().unwrap();
                    Ok(text_for(60_000, original(uri)))
                }
            }));
            let readings: Vec<_> = (0..8)
                .map(|_| {
                    let skill = Arc::clone(&skill);
                    tokio::spawn(async move { look_well(&skill, is_text).await })
                })
                .collect();
            gate.arrival().await;
            settle().await;
            gate.open();
            for reading in readings {
                soon(reading).await.unwrap();
            }
            assert_eq!(shop.read().len(), usize::from(is_old) + 1);
        }
    }
}

#[tokio::test]
async fn read_resource_expired_ttl_returns_cached_content_on_mismatch_without_retrying_async() {
    for is_text in [true, false] {
        for is_longer in [false, true] {
            for ttl in [json!(1000), Value::Null, json!(0), json!(-1)] {
                keeps_the_old_text(is_text, is_longer, ttl).await;
            }
        }
    }
}

async fn keeps_the_old_text(is_text: bool, is_longer: bool, ttl: Value) {
    let (recorder, _guard) = Recorder::start();
    let old = original(place(is_text));
    let shop = Shop::with(entry()).reads(move |uri| Ok(text_for(600_000, original(uri))));
    shop.next("resources/read", Ok(text_for(ttl.clone(), old)));
    let new = other_version(old, is_longer);
    shop.next("resources/read", Ok(text_for(600_000, &new)));
    let skill = shop.skill().await;
    look_well(&skill, is_text).await;
    shop.wait(ttl.as_u64().unwrap_or(0));
    for wait in [0, 0, 1_200_000, 0] {
        shop.wait(wait);
        look_well(&skill, is_text).await;
    }
    assert_eq!(shop.read().len(), 2);
    let warnings = recorder.warnings();
    let [warning] = warnings.as_slice() else {
        panic!("not one warning: {warnings:?}");
    };
    // The address can have private data, so the line has the name of the skill.
    let is_named = warning.contains("unit-converter");
    assert!(
        warning.contains(difference(is_longer)) && is_named,
        "{warning}"
    );
}

#[tokio::test]
async fn get_resource_async_expired_binary_content_returns_cached_bytes_and_preserves_returned_resource_async()
 {
    for changed in [&[1, 2, 3, 4, 5][..], &[4, 3, 2, 1]] {
        let shop = Shop::with(entry()).reads(|_| Ok(picture(&ICON_BYTES)));
        shop.next("resources/read", Ok(picture(&ICON_BYTES)));
        shop.next("resources/read", Ok(picture(changed)));
        let skill = shop.skill().await;
        let name = "assets/icon.bin";
        let retained = document(&skill, name).await.unwrap().unwrap();
        shop.wait(1000);
        for _ in 0..2 {
            assert_eq!(bytes(&skill, name).await.0, ICON_BYTES);
        }
        assert_eq!(data(&retained).0, ICON_BYTES);
        assert_eq!(shop.read().len(), 2);
    }
}

#[tokio::test]
async fn get_resource_async_same_uri_in_different_skill_instances_keeps_separate_snapshots_async() {
    let new = "Updated checklist.";
    let shop = Shop::with(with_checklist(new)).reads(move |_| Ok(text_for(1000, new)));
    shop.next("skills/list", Ok(crate::kit::list([entry()])));
    shop.next("resources/read", Ok(text_for(1000, "Checklist.")));
    let catalog = shop.catalog();
    let (first, replacement) = (one(&catalog).await, one(&catalog).await);
    look_well(&first, false).await;
    let updated = words(&replacement, "references/checklist.md").await;
    assert_eq!(updated.as_deref(), Some(new));
    look_well(&first, false).await;
    assert_eq!(shop.read().len(), 2);
}

#[tokio::test]
async fn read_resource_unchanged_content_uses_new_ttl_without_extending_it_on_hits_async() {
    for is_text in [true, false] {
        let shop = Shop::with(entry()).reads(|uri| Ok(text_for(2000, original(uri))));
        let first = text_for(1000, original(place(is_text)));
        shop.next("resources/read", Ok(first));
        let skill = shop.skill().await;
        for (wait, reads) in [(0, 1), (999, 1), (1, 2), (1000, 2), (999, 2), (1, 3)] {
            shop.wait(wait);
            look_well(&skill, is_text).await;
            assert_eq!(shop.read().len(), reads);
        }
    }
}
