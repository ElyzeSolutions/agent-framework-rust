//! One cache for each person, and how long it stays.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_mcp::{CatalogParts, McpSkillCatalog};

use super::cache_scope::skills_of;
use crate::kit::{Shop, by_person, entry, list_for, look_well, one, search_for, settle, soon};
use crate::support::gate::Gate;

/// A catalog with one cache for each person, and with these limits.
fn parts(shop: &Shop, change: impl FnOnce(&mut CatalogParts)) -> McpSkillCatalog {
    let mut parts = CatalogParts::default();
    change(&mut parts);
    by_person(shop.catalog()).parts(parts).unwrap()
}

fn minute() -> Shop {
    Shop::new(list_for(60_000, [entry()]))
}

#[tokio::test]
async fn get_skills_async_partition_limit_defaults_to100_and_null_allows_unlimited_async() {
    assert_eq!(CatalogParts::default().max, Some(100));
    for is_unlimited in [false, true] {
        let shop = minute();
        let catalog = parts(&shop, |parts| {
            if is_unlimited {
                parts.max = None;
            }
        });
        for index in 0..=100 {
            for _ in 0..2 {
                skills_of(&catalog, &format!("user-{index}")).await;
            }
        }
        assert_eq!(shop.lists(), 101);
        if is_unlimited {
            for index in 0..100 {
                skills_of(&catalog, &format!("user-{index}")).await;
            }
            assert_eq!(shop.lists(), 101);
        }
    }
}

#[tokio::test]
async fn get_skills_async_full_partition_cache_evicts_least_recently_used_and_caches_new_key_async()
{
    for limit in [1, 2, 3, 19, 20, 100] {
        let shop = minute();
        let catalog = parts(&shop, |parts| parts.max = Some(limit));
        for index in 0..limit {
            skills_of(&catalog, &format!("user-{index}")).await;
            shop.wait(1);
        }
        let last = format!("user-{}", limit - 1);
        skills_of(&catalog, &last).await;
        shop.wait(1);
        assert_eq!(shop.lists(), limit);

        for _ in 0..2 {
            skills_of(&catalog, "new-user").await;
        }
        assert_eq!(shop.lists(), limit + 1);
        if limit > 1 {
            skills_of(&catalog, &last).await;
            assert_eq!(shop.lists(), limit + 1);
        }
        skills_of(&catalog, "user-0").await;
        assert_eq!(shop.lists(), limit + 2);
    }
}

#[tokio::test]
async fn get_skills_async_zero_partition_limit_does_not_cache_partitions_async() {
    let shop = minute();
    let catalog = parts(&shop, |parts| parts.max = Some(0));
    for _ in 0..2 {
        skills_of(&catalog, "A").await;
    }
    assert_eq!(shop.lists(), 2);
}

#[tokio::test]
async fn constructor_invalid_partition_retention_throws() {
    let zero = Some(Duration::ZERO);
    let default = CatalogParts::default;
    for (name, parts) in [
        (
            "idle",
            CatalogParts {
                idle: zero,
                ..default()
            },
        ),
        (
            "age",
            CatalogParts {
                age: zero,
                ..default()
            },
        ),
    ] {
        let error = minute().catalog().parts(parts).err().unwrap();
        assert!(error.message().contains(name), "{error}");
    }
}

#[tokio::test]
async fn get_skills_async_partition_sliding_expiration_extends_on_discovery_but_not_resource_reads_async()
 {
    let shop = minute();
    let catalog = parts(&shop, |parts| parts.idle = Some(Duration::from_secs(10)));
    let first = skills_of(&catalog, "A").await;
    shop.wait(9000);
    skills_of(&catalog, "A").await;
    assert_eq!(shop.lists(), 1);
    shop.wait(9000);
    look_well(&first[0], true).await;
    shop.wait(1000);
    skills_of(&catalog, "A").await;
    skills_of(&catalog, "A").await;
    look_well(&first[0], true).await;
    assert_eq!(shop.lists(), 2);
}

#[tokio::test]
async fn get_skills_async_partition_absolute_expiration_expires_despite_discovery_async() {
    let shop = minute();
    let catalog = parts(&shop, |parts| {
        parts.idle = Some(Duration::from_secs(10));
        parts.age = Some(Duration::from_secs(25));
    });
    for (wait, lists) in [(0, 1), (9000, 1), (9000, 1), (7000, 2)] {
        shop.wait(wait);
        skills_of(&catalog, "A").await;
        assert_eq!(shop.lists(), lists);
    }
}

#[tokio::test]
async fn get_skills_async_partition_retention_does_not_change_response_ttl_async() {
    for has_key in [false, true] {
        let shop = Shop::new(list_for(1000, [entry()]));
        let catalog = shop.catalog();
        let catalog = if has_key { by_person(catalog) } else { catalog };
        let limits = CatalogParts {
            idle: Some(Duration::from_secs(10)),
            age: Some(Duration::from_secs(20)),
            ..CatalogParts::default()
        };
        let catalog = catalog.parts(limits).unwrap();
        skills_of(&catalog, "A").await;
        shop.wait(1000);
        skills_of(&catalog, "A").await;
        assert_eq!(shop.lists(), 2);
    }
}

#[tokio::test]
async fn get_skills_async_partition_retention_does_not_evict_default_partition_async() {
    let shop = minute();
    let second = Some(Duration::from_secs(1));
    let limits = CatalogParts {
        max: Some(1),
        idle: second,
        age: second,
    };
    let catalog = shop.catalog().parts(limits).unwrap();
    one(&catalog).await;
    shop.wait(2000);
    one(&catalog).await;
    assert_eq!(shop.lists(), 1);
}

/// A server whose first list waits at the door.
fn slow() -> (Shop, Gate) {
    let (gate, count) = (Gate::new(), Arc::new(AtomicUsize::new(0)));
    let door = gate.clone();
    let shop = minute();
    drop(shop.fake.clone().on_async("skills/list", move |_| {
        let is_first = count.fetch_add(1, Ordering::SeqCst) == 0;
        let door = door.clone();
        async move {
            if is_first {
                door.pass().await;
            }
            Ok(list_for(60_000, [entry()]))
        }
    }));
    (shop, gate)
}

#[tokio::test]
async fn get_skills_async_partition_eviction_preserves_in_flight_discovery_async() {
    for by_number in [false, true] {
        let (shop, gate) = slow();
        let catalog = Arc::new(parts(&shop, |parts| {
            if by_number {
                parts.max = Some(1);
            } else {
                parts.age = Some(Duration::from_secs(1));
            }
        }));
        let first = search_for(&catalog, "A");
        gate.arrival().await;
        shop.wait(1000);
        let name = if by_number { "B" } else { "A" };
        let second = soon(skills_of(&catalog, name)).await;
        assert!(!first.is_finished());
        look_well(&second[0], true).await;
        assert_eq!(shop.lists(), 2);
        gate.open();
        let retained = soon(first).await.unwrap().unwrap();
        look_well(&retained[0], true).await;
    }
}

#[tokio::test]
async fn get_skills_async_cache_partitions_expire_independently_async() {
    let shop = Shop::new(list_for(1000, [entry()]));
    let catalog = by_person(shop.catalog());
    for (wait, name, lists) in [(0, "A", 1), (500, "B", 2), (500, "A", 3), (0, "B", 3)] {
        shop.wait(wait);
        skills_of(&catalog, name).await;
        assert_eq!(shop.lists(), lists);
    }
}

#[tokio::test]
async fn get_skills_async_concurrent_partition_creation_shares_partition_per_key_async() {
    for max in [None, Some(2)] {
        let shop = minute();
        let catalog = Arc::new(parts(&shop, |parts| parts.max = max));
        let names = (0..32).map(|index| if index % 2 == 0 { "A" } else { "B" });
        let searches: Vec<_> = names.map(|name| search_for(&catalog, name)).collect();
        for search in searches {
            assert_eq!(soon(search).await.unwrap().unwrap().len(), 1);
        }
        assert_eq!(shop.lists(), 2);
    }
}

#[tokio::test]
async fn get_skills_async_concurrent_cache_partitions_do_not_block_each_other_async() {
    let (shop, gate) = slow();
    let catalog = Arc::new(by_person(shop.catalog()));
    let first = search_for(&catalog, "A");
    gate.arrival().await;
    let same = search_for(&catalog, "A");
    assert_eq!(soon(skills_of(&catalog, "B")).await.len(), 1);
    settle().await;
    assert!(!first.is_finished() && !same.is_finished());
    gate.open();
    for search in [first, same] {
        assert_eq!(soon(search).await.unwrap().unwrap().len(), 1);
    }
    assert_eq!(shop.lists(), 2);
}
