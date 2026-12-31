//! Asks for one skill again when a file is not the one of the list.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use crate::kit::{
    CHECKLIST, OTHER_ROOT, ROOT, SKILL, Shop, TEXT, all, document, entry, entry_at, entry_of,
    entry_with, file, got, list_for, load, load_failure, look, look_well, one, original, place,
    search, settle, soon, text, text_for, with, words,
};
use crate::support::gate::Gate;

const OTHER: &str = "skill://other/unit-converter/SKILL.md";

fn changed() -> String {
    format!("{TEXT}\nChanged.")
}

/// A server with two skills whose texts are all changed, so each text is refused.
fn two(ttl: i64) -> Shop {
    Shop::new(list_for(ttl, [entry(), entry_at(OTHER_ROOT)]))
        .reads(|_| Ok(text_for(1000, &changed())))
}

/// The address that a request asks for.
fn uri(params: &Value) -> &str {
    params["uri"].as_str().unwrap()
}

#[tokio::test]
async fn get_skills_async_refreshed_frontmatter_preserves_separate_advertised_snapshots_async() {
    let version = |license: &str, owner: &str, nested: i64, more: &str| {
        let content = format!(
            "---\nname: unit-converter\ndescription: Convert units.\nlicense: {license}\nmetadata: {{owner: {owner}}}\n\
             future-field: {{nested: {nested}}}\n{more}---\nInstructions of {owner}."
        );
        let entry = with(
            entry_with(ROOT, &content),
            "/frontmatter/license",
            json!(license),
        );
        let entry = with(entry, "/frontmatter/metadata", json!({"owner": owner}));
        let future = json!({"nested": nested});
        (with(entry, "/frontmatter/future-field", future), content)
    };
    let (first, first_text) = version("MIT", "First", 42, "");
    let (second, second_text) = version("Apache-2.0", "Second", 84, "new-field: null\n");
    let second = with(second, "/frontmatter/new-field", Value::Null);
    let shop = Shop::new(list_for(60_000, [first]));
    for answer in [&changed(), &first_text, &second_text] {
        shop.next("resources/read", Ok(text_for(1000, answer)));
    }
    shop.next("skills/get", Ok(got(second, 60_000)));
    let catalog = shop.catalog();
    let original = one(&catalog).await;
    load_failure(&original).await;
    let refreshed = one(&catalog).await;
    assert_eq!(load(&original).await.unwrap(), first_text);
    assert_eq!(load(&refreshed).await.unwrap(), second_text);
    for (skill, license, owner) in [
        (&original, "MIT", "First"),
        (&refreshed, "Apache-2.0", "Second"),
    ] {
        let found = skill.frontmatter();
        assert_eq!(found.license.as_deref(), Some(license));
        assert_eq!(json!(found.metadata), json!({"owner": owner}));
    }
    assert_eq!((shop.lists(), shop.gets(), shop.read().len()), (1, 1, 3));
}

#[tokio::test]
async fn get_skills_async_refreshed_skill_ttl_preserves_catalog_lifetime_async() {
    for (ttl, remaining, is_list_first) in [
        (1000, 1000, false),
        (60_000, 50_000, true),
        (i64::MAX, 50_000, true),
    ] {
        let updated = move || got(entry_with(ROOT, &changed()), ttl);
        let shop = two(60_000).on("skills/get", move |_| Ok(updated()));
        let catalog = shop.catalog();
        let original = all(&catalog).await;
        shop.wait(10_000);
        load_failure(&original[0]).await;
        all(&catalog).await;
        shop.wait(remaining - 1);
        all(&catalog).await;
        assert_eq!((shop.lists(), shop.gets()), (1, 1));
        shop.wait(1);
        all(&catalog).await;
        if is_list_first {
            assert_eq!((shop.lists(), shop.gets()), (2, 1));
        } else {
            assert_eq!((shop.lists(), shop.gets()), (1, 2));
            shop.wait(50_000 - remaining);
            all(&catalog).await;
            assert_eq!((shop.lists(), shop.gets()), (2, 2));
        }
    }
}

#[tokio::test]
async fn get_skills_async_refreshed_skill_missing_or_nonpositive_ttl_refreshes_only_that_skill_on_next_access_async()
 {
    let null = with(got(entry(), Value::Null), "/ttlMs", Value::Null);
    for answer in [
        got(entry(), Value::Null),
        null,
        got(entry(), 0),
        got(entry(), -1),
        got(entry(), i64::MIN),
    ] {
        let shop = two(60_000).on("skills/get", move |_| Ok(answer.clone()));
        let catalog = shop.catalog();
        load_failure(&all(&catalog).await[0]).await;
        for gets in [1, 2] {
            assert_eq!(all(&catalog).await.len(), 2);
            assert_eq!(shop.uris("skills/get"), vec![SKILL; gets]);
        }
        assert_eq!(shop.lists(), 1);
    }
}

#[tokio::test]
async fn get_skills_async_multiple_refreshed_skill_ttls_keep_independent_expirations_async() {
    for (is_first_shorter, delay, remaining, is_apart) in [
        (true, 600, 400, false),
        (false, 600, 1000, false),
        (true, 1100, 0, false),
        (true, 600, 400, true),
    ] {
        let shop = two(60_000);
        let (clock, gets) = (shop.clock.clone(), std::sync::Mutex::new(0));
        let shop = shop.on("skills/get", move |params| {
            let mut gets = gets.lock().unwrap();
            *gets += 1;
            if *gets == 2 {
                clock.advance(Duration::from_millis(delay));
            }
            let is_short = (*gets == 1) == is_first_shorter;
            let skill = entry_of(uri(params), TEXT);
            Ok(got(skill, if is_short { 1000 } else { 5000 }))
        });
        let catalog = shop.catalog();
        let original = all(&catalog).await;
        load_failure(&original[0]).await;
        if is_apart {
            all(&catalog).await;
        }
        load_failure(&original[1]).await;
        all(&catalog).await;
        assert_eq!(shop.uris("skills/get"), [SKILL, OTHER]);
        if remaining > 0 {
            shop.wait(remaining - 1);
            all(&catalog).await;
            assert_eq!(shop.gets(), 2);
            shop.wait(1);
        }
        all(&catalog).await;
        let expired = if is_first_shorter { SKILL } else { OTHER };
        assert_eq!(shop.uris("skills/get"), [SKILL, OTHER, expired]);
        assert_eq!(shop.lists(), 1);
    }
}

#[tokio::test]
async fn get_skills_async_verification_failure_refreshes_manifest_on_next_request_async() {
    let root = "skill://FIRST/%73cope/unit-converter/";
    let address = format!("{root}SKILL.md");
    let updated = got(entry_with(root, &changed()), 60_000);
    let shop = Shop::new(list_for(60_000, [entry_at(root)]))
        .reads(|_| Ok(text(&changed())))
        .on("skills/get", move |_| Ok(updated.clone()));
    let catalog = shop.catalog();
    let original = one(&catalog).await;
    load_failure(&original).await;
    assert_eq!(shop.gets(), 0);
    let replacement = one(&catalog).await;
    assert_eq!(shop.uris("skills/get"), [address.as_str()]);
    assert_eq!(shop.read().len(), 1);
    assert_eq!(load(&replacement).await.unwrap(), changed());
    load_failure(&original).await;
    assert_eq!(shop.read(), vec![address; 3]);
    assert_eq!(shop.gets(), 1);
}

#[tokio::test]
async fn get_skills_async_manifest_refresh_keeps_resource_set_bound_to_each_skill_version_async() {
    let (guide, added) = ("references/checklist.md", "references/updated.md");
    let added_uri = format!("{ROOT}{added}");
    for is_targeted in [true, false] {
        let files = file(&added_uri, "Updated reference.");
        let updated = with(entry_with(ROOT, &changed()), "/resources/1", files);
        let answer = got(updated.clone(), 60_000);
        let new = added_uri.clone();
        let shop = Shop::new(list_for(1000, [updated]))
            .on("skills/get", move |_| Ok(answer.clone()))
            .reads(move |uri| {
                Ok(text(match uri {
                    CHECKLIST => "Checklist.",
                    uri if uri == new => "Updated reference.",
                    _ => return Ok(text(&changed())),
                }))
            });
        shop.next("skills/list", Ok(list_for(1000, [entry()])));
        let catalog = shop.catalog();
        let original = one(&catalog).await;
        look_well(&original, false).await;
        load_failure(&original).await;
        if !is_targeted {
            shop.wait(1000);
        }
        let replacement = one(&catalog).await;
        let calls = if is_targeted { (1, 1) } else { (2, 0) };
        assert_eq!((shop.lists(), shop.gets()), calls);
        assert!(words(&original, added).await.is_none());
        assert!(words(&replacement, guide).await.is_none());

        assert_eq!(load(&replacement).await.unwrap(), changed());
        let new = words(&replacement, added).await;
        assert_eq!(new.as_deref(), Some("Updated reference."));
        look_well(&original, false).await;
        load_failure(&original).await;
        assert_eq!(shop.read(), [CHECKLIST, SKILL, SKILL, &added_uri, SKILL]);
    }
}

#[tokio::test]
async fn get_skills_async_expired_resource_refetches_without_changing_catalog_async() {
    for is_text in [true, false] {
        let shop = Shop::new(list_for(10_000, [entry(), entry_at(OTHER_ROOT)]))
            .reads(|uri| Ok(text_for(1000, original(uri))));
        let catalog = shop.catalog();
        let skill = &all(&catalog).await[0];
        for (wait, reads) in [(0, 1), (999, 1), (1, 2), (0, 2)] {
            shop.wait(wait);
            look_well(skill, is_text).await;
            assert_eq!(shop.read().len(), reads);
        }
        all(&catalog).await;
        assert_eq!((shop.lists(), shop.gets()), (1, 0));
    }
}

#[tokio::test]
async fn get_skills_async_verification_failure_queues_owning_skill_refresh_async() {
    for is_text in [true, false] {
        for is_known in [false, true] {
            for is_longer in [false, true] {
                refreshes_the_owner(is_text, is_known, is_longer).await;
            }
        }
    }
}

async fn refreshes_the_owner(is_text: bool, is_known: bool, is_longer: bool) {
    let old = original(place(is_text));
    let new = match (is_longer, is_text) {
        (true, _) => format!("{old}\nUpdated."),
        (false, true) => old.replace("Instructions.", "Changed text."),
        (false, false) => "Different.".to_owned(),
    };
    let index = usize::from(!is_text);
    let changed_file = file(place(is_text), &new);
    let updated = with(entry(), &format!("/resources/{index}"), changed_file);
    let is_changed = Arc::new(AtomicBool::new(false));
    let (switch, answer) = (Arc::clone(&is_changed), new.clone());
    let shop = Shop::new(list_for(10_000, [entry(), entry_at(OTHER_ROOT)]))
        .reads(move |_| {
            let is_changed = switch.load(Ordering::SeqCst);
            Ok(text_for(1000, if is_changed { &answer } else { old }))
        })
        .on("skills/get", move |_| Ok(got(updated.clone(), 10_000)));
    let catalog = shop.catalog();
    let first = &all(&catalog).await[0];
    if is_known {
        look_well(first, is_text).await;
        shop.wait(1000);
    }
    is_changed.store(true, Ordering::SeqCst);

    // A version that was good once stays. Without one there is only an error.
    for _ in 0..2 {
        if is_known {
            look_well(first, is_text).await;
            continue;
        }
        let error = look(first, is_text).await.unwrap_err();
        let reason = if is_longer {
            "byte size"
        } else {
            "SHA-256 digest"
        };
        assert!(error.message().contains(reason), "{error}");
    }
    assert_eq!((shop.gets(), shop.read().len()), (0, 2));

    let refreshed = &all(&catalog).await[0];
    assert_eq!(shop.uris("skills/get"), [SKILL]);
    assert_eq!(look(refreshed, is_text).await.unwrap(), new);
    if is_known {
        look_well(first, is_text).await;
    } else {
        look(first, is_text).await.unwrap_err();
    }
    let reads = if is_known { 3 } else { 4 };
    all(&catalog).await;
    let calls = (shop.lists(), shop.gets(), shop.read().len());
    assert_eq!(calls, (1, 1, reads));
}

#[tokio::test]
async fn get_skills_async_refreshed_manifest_unchanged_still_rejects_mismatching_content_async() {
    let shop = Shop::new(list_for(10_000, [entry()]))
        .reads(|_| Ok(text(&changed())))
        .on("skills/get", |_| Ok(got(entry(), 10_000)));
    let catalog = shop.catalog();
    for gets in 0..2 {
        load_failure(&one(&catalog).await).await;
        assert_eq!(shop.gets(), gets);
    }
    one(&catalog).await;
    assert_eq!(shop.gets(), 2);
}

/// A server whose first `skills/get` waits at the door.
fn slow_refresh(shop: &Shop) -> Gate {
    let (gate, is_first) = (Gate::new(), Arc::new(AtomicBool::new(true)));
    let door = gate.clone();
    drop(shop.fake.clone().on_async("skills/get", move |params| {
        let is_slow = is_first.swap(false, Ordering::SeqCst);
        let door = door.clone();
        async move {
            if is_slow {
                door.pass().await;
            }
            let uri = params["uri"].as_str().unwrap();
            Ok(got(entry_of(uri, TEXT), 10_000))
        }
    }));
    gate
}

#[tokio::test]
async fn get_skills_async_canceled_verification_refresh_retries_pending_skill_async() {
    let shop = two(10_000);
    let gate = slow_refresh(&shop);
    let catalog = Arc::new(shop.catalog());
    load_failure(&all(&*catalog).await[0]).await;
    let first = search(&catalog);
    gate.arrival().await;
    let waiter = search(&catalog);
    settle().await;
    first.abort();
    assert_eq!(soon(waiter).await.unwrap().unwrap().len(), 2);
    assert!(first.await.err().unwrap().is_cancelled());
    all(&*catalog).await;
    assert_eq!((shop.lists(), shop.gets()), (1, 2));
}

#[tokio::test]
async fn get_skills_async_concurrent_verification_refreshes_share_published_catalog_async() {
    let shop = two(10_000);
    let gate = slow_refresh(&shop);
    let catalog = Arc::new(shop.catalog());
    let original = &all(&*catalog).await[0];
    load_failure(original).await;
    let searches: Vec<_> = (0..8).map(|_| search(&catalog)).collect();
    gate.arrival().await;
    // A run that has the old version is not stopped by the search.
    load_failure(original).await;
    gate.open();
    for search in searches {
        assert_eq!(soon(search).await.unwrap().unwrap().len(), 2);
    }
    assert_eq!((shop.lists(), shop.gets()), (1, 1));
}

#[tokio::test]
async fn get_skills_async_verification_failure_during_refresh_remains_pending_for_other_skill_async()
 {
    for first in [0, 1] {
        let shop = two(10_000);
        let gate = slow_refresh(&shop);
        let catalog = Arc::new(shop.catalog());
        let original = all(&*catalog).await;
        load_failure(&original[first]).await;
        let refresh = search(&catalog);
        gate.arrival().await;
        load_failure(&original[1 - first]).await;
        gate.open();
        soon(refresh).await.unwrap().unwrap();
        all(&*catalog).await;
        let mut expected = [SKILL, OTHER];
        if first == 1 {
            expected.reverse();
        }
        assert_eq!(shop.uris("skills/get"), expected);
    }
}

#[tokio::test]
async fn get_skills_async_expired_listing_takes_precedence_over_queued_verification_refresh_async()
{
    for is_targeted_first in [false, true] {
        let updated = got(entry_with(ROOT, &changed()), 10_000);
        let shop = Shop::new(list_for(1000, [entry()]))
            .reads(|_| Ok(text_for(1000, &changed())))
            .on("skills/get", move |_| Ok(updated.clone()));
        let catalog = shop.catalog();
        let original = one(&catalog).await;
        shop.wait(999);
        load_failure(&original).await;
        if is_targeted_first {
            one(&catalog).await;
        }
        shop.wait(1);
        one(&catalog).await;
        let gets = usize::from(is_targeted_first);
        assert_eq!((shop.lists(), shop.gets()), (2, gets));
    }
}

#[tokio::test]
async fn get_skills_async_resource_ttl_hints_refetch_only_expired_content_async() {
    for (ttl, reads) in [
        (Value::Null, 2),
        (json!(0), 2),
        (json!(-1), 2),
        (json!(i64::MIN), 2),
        (json!(i64::MAX), 1),
    ] {
        let shop = Shop::with(entry()).reads(move |_| Ok(text_for(ttl.clone(), TEXT)));
        let catalog = shop.catalog();
        let skill = one(&catalog).await;
        look_well(&skill, true).await;
        shop.clock.advance(Duration::from_hours(365 * 24));
        look_well(&skill, true).await;
        one(&catalog).await;
        let calls = (shop.lists(), shop.gets(), shop.read().len());
        assert_eq!(calls, (1, 0, reads));
    }
}

#[tokio::test]
async fn get_skills_async_listing_refresh_keeps_held_manifest_and_returned_resources_async() {
    let new = "Updated checklist.";
    let updated = with(entry(), "/resources/1", file(CHECKLIST, new));
    let shop = Shop::new(list_for(1000, [updated])).reads(move |_| Ok(text_for(1000, new)));
    shop.next("skills/list", Ok(list_for(1000, [entry()])));
    shop.next("resources/read", Ok(text_for(1000, "Checklist.")));
    let catalog = shop.catalog();
    let original = one(&catalog).await;
    let name = "references/checklist.md";
    let retained = document(&original, name).await.unwrap().unwrap();
    shop.wait(1000);
    let replacement = one(&catalog).await;
    look_well(&original, false).await;
    assert_eq!(words(&replacement, name).await.as_deref(), Some(new));
    assert_eq!(crate::support::text(&retained), "Checklist.");
    assert_eq!(
        shop.fake.methods(),
        [
            "skills/list",
            "resources/read",
            "skills/list",
            "resources/read",
            "resources/read"
        ]
    );
    // The old skill does not make the new one old.
    one(&catalog).await;
    assert_eq!((shop.lists(), shop.gets()), (2, 0));
}

#[tokio::test]
async fn get_skills_async_disposed_source_retained_skill_refetches_expired_content_async() {
    for is_text in [true, false] {
        let shop =
            Shop::new(list_for(10_000, [entry()])).reads(|uri| Ok(text_for(1000, original(uri))));
        let catalog = shop.catalog();
        let skill = one(&catalog).await;
        look_well(&skill, is_text).await;
        drop(catalog);
        shop.wait(1000);
        look_well(&skill, is_text).await;
        assert_eq!(shop.read().len(), 2);
    }
}
