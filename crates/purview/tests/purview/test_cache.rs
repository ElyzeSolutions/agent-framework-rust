use std::time::Duration;

use agent_framework_purview::model::{PolicyLocation, ProtectionScopesRequest};
use agent_framework_purview::{MemoryCache, PurviewCache, scopes_key};
use agent_framework_testkit::ManualClock;
use serde_json::{Value, json};

const HOUR: Duration = Duration::from_hours(1);

fn request(application: &str) -> ProtectionScopesRequest {
    let mut request = ProtectionScopesRequest::new("user1", "tenant1");
    request.locations = vec![PolicyLocation::new(
        PolicyLocation::APPLICATION,
        application,
    )];
    request
}

async fn get(cache: &MemoryCache, key: &str) -> Option<Value> {
    cache.get(key).await.unwrap()
}

async fn set(cache: &MemoryCache, key: &str, value: Value, time: Duration) {
    cache.set(key, value, time).await.unwrap();
}

/// A text with this number of bytes of JSON.
fn text(letter: &str, bytes: usize) -> Value {
    letter.repeat(bytes - 2).into()
}

mod test_in_memory_cache_provider {
    use super::*;

    #[tokio::test]
    async fn test_cache_set_and_get() {
        let cache = MemoryCache::new(1000);
        set(&cache, "key1", json!("value1"), HOUR).await;
        assert_eq!(get(&cache, "key1").await, Some(json!("value1")));
    }

    #[tokio::test]
    async fn test_cache_get_nonexistent_key() {
        assert_eq!(get(&MemoryCache::new(1000), "nonexistent").await, None);
    }

    #[tokio::test]
    async fn test_cache_expiration() {
        let clock = ManualClock::default();
        let cache = MemoryCache::new(1000).with_clock(clock.clone());
        set(&cache, "key1", json!("value1"), Duration::from_secs(1)).await;
        assert_eq!(get(&cache, "key1").await, Some(json!("value1")));
        clock.advance(Duration::from_millis(1100));
        assert_eq!(get(&cache, "key1").await, None);
        assert_eq!(cache.bytes(), 0);
    }

    #[tokio::test]
    async fn test_cache_custom_ttl() {
        let clock = ManualClock::default();
        let cache = MemoryCache::new(1000).with_clock(clock.clone());
        set(&cache, "key1", json!("value1"), Duration::from_secs(1)).await;
        set(&cache, "key2", json!("value2"), Duration::from_secs(10)).await;
        clock.advance(Duration::from_millis(1100));
        assert_eq!(get(&cache, "key1").await, None);
        assert_eq!(get(&cache, "key2").await, Some(json!("value2")));
    }

    #[tokio::test]
    async fn test_cache_update_existing_key() {
        let cache = MemoryCache::new(1000);
        set(&cache, "key1", json!("value1"), HOUR).await;
        set(&cache, "key1", json!("value2"), HOUR).await;
        assert_eq!(get(&cache, "key1").await, Some(json!("value2")));
    }

    #[tokio::test]
    async fn test_cache_remove() {
        let cache = MemoryCache::new(1000);
        set(&cache, "key1", json!("value1"), HOUR).await;
        cache.remove("key1").await.unwrap();
        assert_eq!(get(&cache, "key1").await, None);
    }

    #[tokio::test]
    async fn test_cache_remove_nonexistent_key() {
        MemoryCache::new(1000).remove("nonexistent").await.unwrap();
    }

    #[tokio::test]
    async fn test_cache_size_limit_eviction() {
        let cache = MemoryCache::new(200);
        for (key, letter) in [("key1", "a"), ("key2", "b"), ("key3", "c")] {
            set(&cache, key, text(letter, 52), HOUR).await;
        }
        set(&cache, "key4", text("d", 102), HOUR).await;
        assert_eq!(get(&cache, "key1").await, None);
        assert!(get(&cache, "key4").await.is_some());
    }

    #[tokio::test]
    async fn test_estimate_size_with_pydantic_model() {
        let cache = MemoryCache::new(1000);
        let value = serde_json::to_value(request("app-id")).unwrap();
        set(&cache, "key1", value.clone(), HOUR).await;
        assert_eq!(cache.bytes(), value.to_string().len());
        assert_eq!(get(&cache, "key1").await, Some(value));
    }

    #[tokio::test]
    async fn test_cache_multiple_updates() {
        let cache = MemoryCache::new(1000);
        set(&cache, "key1", text("a", 102), HOUR).await;
        assert_eq!(cache.bytes(), 102);
        set(&cache, "key1", text("b", 202), HOUR).await;
        assert_eq!(cache.bytes(), 202);
    }

    #[tokio::test]
    async fn test_eviction_with_stale_heap_entries() {
        let cache = MemoryCache::new(500);
        set(&cache, "key1", text("a", 102), Duration::from_secs(10)).await;
        set(&cache, "key2", text("b", 102), Duration::from_secs(10)).await;
        set(&cache, "key1", text("c", 102), Duration::from_secs(20)).await;
        set(&cache, "key3", text("d", 302), HOUR).await;
        assert!(get(&cache, "key1").await.is_some());
        assert_eq!(get(&cache, "key2").await, None);
    }

    #[tokio::test]
    async fn test_growing_entry_at_capacity_maintains_size_and_evicts_other_entry() {
        let cache = MemoryCache::new(20);
        set(&cache, "older", text("a", 8), Duration::from_secs(10)).await;
        set(&cache, "newer", text("b", 8), Duration::from_secs(20)).await;
        assert_eq!(cache.bytes(), 16);

        set(&cache, "older", text("c", 16), Duration::from_secs(30)).await;
        assert_eq!(get(&cache, "newer").await, None);
        assert_eq!(get(&cache, "older").await, Some(text("c", 16)));
        assert_eq!(cache.bytes(), 16);

        cache.remove("older").await.unwrap();
        assert_eq!(cache.bytes(), 0);
    }
}

mod test_create_protection_scopes_cache_key {
    use super::*;

    #[test]
    fn test_cache_key_deterministic() {
        assert_eq!(
            scopes_key(&request("app-id")),
            scopes_key(&request("app-id"))
        );
    }

    #[test]
    fn test_cache_key_different_for_different_requests() {
        assert_ne!(
            scopes_key(&request("app-id1")),
            scopes_key(&request("app-id2"))
        );
    }

    #[test]
    fn test_cache_key_excludes_correlation_id() {
        let [mut one, mut two] = [request("app-id"), request("app-id")];
        one.correlation_id = "corr1".to_owned();
        two.correlation_id = "corr2".to_owned();
        assert_eq!(scopes_key(&one), scopes_key(&two));
    }

    #[test]
    fn test_cache_key_format() {
        let key = scopes_key(&request("app-id"));
        let hash = key.strip_prefix("purview:protection_scopes:").unwrap();
        assert_eq!(hash.len(), 64);
    }
}
