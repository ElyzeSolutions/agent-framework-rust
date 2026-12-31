//! The limit for all that a catalog of skills keeps.

use std::sync::Arc;
use std::time::{Instant, SystemTime};

use agent_framework_core::Clock;
use agent_framework_mcp::{CatalogCache, McpSkillCatalog};
use agent_framework_skills::{Skill, SkillsSource};

use crate::kit::{self, Shop, all, by_person, dynamic, list_for, load, one, person, text, words};

/// A server with one skill that has each file that the model asks for. Each has the number of its name as its size.
fn shop() -> Shop {
    Shop::new(list_for(i64::MAX, [dynamic()])).reads(|uri| {
        let name = uri.rsplit('/').next().unwrap();
        let size = name.trim_end_matches(".md").rsplit('-').next().unwrap();
        let size = size.parse::<usize>();
        Ok(text(&size.map_or_else(
            |_| kit::TEXT.to_owned(),
            |size| "x".repeat(size),
        )))
    })
}

fn entries(limit: usize) -> CatalogCache {
    CatalogCache {
        entries: Some(limit),
        ..CatalogCache::default()
    }
}

fn bytes(limit: usize) -> CatalogCache {
    CatalogCache {
        bytes: Some(limit),
        ..CatalogCache::default()
    }
}

/// Reads files, and gives how many of them the server had to send.
async fn sent(shop: &Shop, skill: &Arc<dyn Skill>, names: &[&str]) -> usize {
    let before = shop.read().len();
    for name in names {
        let size = name.rsplit('-').next().unwrap().trim_end_matches(".md");
        let words = words(skill, name).await.unwrap();
        assert_eq!(words.len(), size.parse::<usize>().unwrap(), "{name}");
    }
    shop.read().len() - before
}

#[tokio::test]
async fn the_longest_unused_file_goes_first() {
    let shop = shop();
    // The list and two files.
    let catalog = shop.catalog().cache(entries(3));
    let skill = one(&catalog).await;
    assert_eq!(
        sent(&shop, &skill, &["a-10.md", "b-10.md", "a-10.md"]).await,
        2
    );
    one(&catalog).await;
    assert_eq!(sent(&shop, &skill, &["c-10.md"]).await, 1);
    // `b` made room, and `a` was in use after it.
    assert_eq!(sent(&shop, &skill, &["a-10.md", "c-10.md"]).await, 0);
    one(&catalog).await;
    assert_eq!(sent(&shop, &skill, &["b-10.md"]).await, 1);
    assert_eq!(shop.lists(), 1);
}

#[tokio::test]
async fn the_bytes_of_all_files_have_a_limit() {
    let shop = shop();
    let catalog = shop.catalog().cache(bytes(4000));
    let skill = one(&catalog).await;
    let files = ["a-1000.md", "b-1000.md", "c-1000.md"];
    assert_eq!(sent(&shop, &skill, &files).await, 3);
    assert_eq!(sent(&shop, &skill, &files).await, 0);
    // A file that has no room at all does not send the others away.
    assert_eq!(sent(&shop, &skill, &["huge-4001.md"; 2]).await, 2);
    assert_eq!(sent(&shop, &skill, &files).await, 0);
    one(&catalog).await;
    assert_eq!(sent(&shop, &skill, &["d-1500.md"]).await, 1);
    assert_eq!(sent(&shop, &skill, &["c-1000.md", "d-1500.md"]).await, 0);
    assert_eq!(sent(&shop, &skill, &["a-1000.md"]).await, 1);
    assert_eq!(shop.lists(), 1, "the list was always in use");
}

/// One limit counts for all persons. Each one alone is far below it.
#[tokio::test]
async fn all_persons_share_the_limit() {
    let shop = shop();
    let catalog = by_person(shop.catalog()).cache(entries(4));
    let names: Vec<_> = (0..10).map(|number| format!("person-{number}")).collect();
    for name in &names {
        let skill = catalog.skills(&person(name)).await.unwrap().remove(0);
        assert_eq!(sent(&shop, &skill, &["a-10.md"]).await, 1);
    }
    assert_eq!(shop.lists(), 10);
    // The last two are still there, each with a list and a file.
    for (name, is_kept) in [(&names[9], true), (&names[8], true), (&names[0], false)] {
        let (lists, new) = (shop.lists(), usize::from(!is_kept));
        let skill = catalog.skills(&person(name)).await.unwrap().remove(0);
        assert_eq!(sent(&shop, &skill, &["a-10.md"]).await, new, "{name}");
        assert_eq!(shop.lists() - lists, new, "{name}");
    }
}

#[tokio::test]
async fn a_run_goes_on_when_its_list_left_the_cache() {
    let shop = shop();
    let catalog = by_person(shop.catalog()).cache(entries(1));
    let of_ann = catalog.skills(&person("ann")).await.unwrap().remove(0);
    assert_eq!(load(&of_ann).await.unwrap(), kit::TEXT);
    catalog.skills(&person("ben")).await.unwrap();
    assert_eq!(load(&of_ann).await.unwrap(), kit::TEXT);
    assert_eq!(sent(&shop, &of_ann, &["a-10.md"]).await, 1);
}

#[tokio::test]
async fn a_limit_of_zero_keeps_nothing() {
    for limits in [entries(0), bytes(0)] {
        let shop = shop();
        let catalog = shop.catalog().cache(limits);
        for round in 1..=2 {
            let skill = one(&catalog).await;
            assert_eq!(sent(&shop, &skill, &["empty-0.md", "a-10.md"]).await, 2);
            assert_eq!(shop.lists(), round);
        }
    }
}

/// The limit of one skill counts only what is there. A file that left the cache does not use it.
#[tokio::test]
async fn a_file_that_left_the_cache_is_not_in_the_limit_of_its_skill() {
    let shop = shop();
    let limits = kit::limits(|limits| limits.resources = 4);
    let catalog = shop.catalog().limits(limits).unwrap().cache(entries(3));
    let skill = one(&catalog).await;
    for number in 0..20 {
        let name = format!("file-{number}-10.md");
        assert_eq!(sent(&shop, &skill, &[&name]).await, 1);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_readers_and_a_small_cache_give_the_right_files() {
    let shop = Arc::new(shop());
    let catalog = Arc::new(by_person(shop.catalog()).cache(entries(5)));
    let readers = (0..16_usize).map(|number| {
        let catalog = Arc::clone(&catalog);
        tokio::spawn(async move {
            for round in 0..100 {
                let name = format!("person-{}", (number + round) % 4);
                let skill = catalog.skills(&person(&name)).await.unwrap().remove(0);
                for file in 0..4 {
                    let size = (number + round + file) % 7;
                    let words = words(&skill, &format!("file-{size}.md")).await;
                    assert_eq!(words.unwrap().len(), size);
                }
            }
        })
    });
    let work = async {
        for reader in readers.collect::<Vec<_>>() {
            reader.await.unwrap();
        }
    };
    kit::soon(work).await;
}

struct Still;

impl Clock for Still {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn wall(&self) -> SystemTime {
        SystemTime::now()
    }
}

/// The store has the lists, and the lists know the store.
#[tokio::test]
async fn a_catalog_that_is_dropped_frees_its_cache() {
    let shop = shop();
    let clock: Arc<dyn Clock> = Arc::new(Still);
    let is_used = Arc::downgrade(&clock);
    let catalog = McpSkillCatalog::new(shop.fake.server()).clock(clock);
    let skill = one(&catalog).await;
    assert_eq!(sent(&shop, &skill, &["a-10.md"]).await, 1);
    drop(skill);
    assert_eq!(all(&catalog).await.len(), 1);
    assert!(is_used.upgrade().is_some());
    drop(catalog);
    assert!(is_used.upgrade().is_none());
}
