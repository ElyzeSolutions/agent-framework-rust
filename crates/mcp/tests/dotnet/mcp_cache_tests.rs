//! The limits of the files that a skill keeps.

use std::sync::Arc;

use agent_framework_mcp::{McpError, McpSkillCatalog};

use crate::kit::{
    INTERNAL, Shop, document, document_failure, dynamic, limits, one, settle, soon, text_for, words,
};
use crate::support::gate::Gate;

fn limited(shop: &Shop, files: usize, bytes: usize) -> McpSkillCatalog {
    let limits = limits(|limits| {
        limits.resources = files;
        limits.bytes = bytes;
    });
    shop.catalog().limits(limits).unwrap()
}

#[tokio::test]
async fn get_or_refresh_async_failed_or_canceled_first_read_removes_empty_state_async() {
    for is_stopped in [false, true] {
        let gate = Gate::new();
        let door = gate.clone();
        let shop = Shop::with(dynamic());
        drop(shop.fake.clone().on_async("resources/read", move |params| {
            let door = door.clone();
            async move {
                if params["uri"].as_str().unwrap().ends_with("/first") {
                    door.pass().await;
                    return Err(McpError::rpc(INTERNAL, "The read failed."));
                }
                Ok(text_for(1000, "content"))
            }
        }));
        // There is room for one file only, so nothing of the first read may stay.
        let skill = one(&limited(&shop, 1, 1000)).await;
        let first = tokio::spawn({
            let skill = Arc::clone(&skill);
            async move { document(&skill, "first").await.map(|_| ()) }
        });
        gate.arrival().await;
        if is_stopped {
            first.abort();
            assert!(first.await.unwrap_err().is_cancelled());
        } else {
            gate.open();
            assert!(soon(first).await.unwrap().is_err());
        }
        assert_eq!(words(&skill, "other").await.as_deref(), Some("content"));
    }
}

#[tokio::test]
async fn get_or_refresh_async_rejected_refresh_keeps_previous_entry_and_totals_async() {
    let shop = Shop::with(dynamic());
    for text in ["1234", &"x".repeat(11), "123456"] {
        shop.next("resources/read", Ok(text_for(1000, text)));
    }
    let skill = one(&limited(&shop, 512, 10)).await;
    assert_eq!(words(&skill, "resource").await.as_deref(), Some("1234"));
    shop.wait(1000);
    document_failure(&skill, "resource").await;
    // The old 4 bytes still count, and there is room for exactly 6 more.
    assert_eq!(words(&skill, "other").await.as_deref(), Some("123456"));
    shop.next("resources/read", Ok(text_for(1000, "12345")));
    let reason = document_failure(&skill, "resource").await;
    assert!(reason.contains("total size limit of 10"), "{reason}");
    shop.next("resources/read", Ok(text_for(1000, "4321")));
    assert_eq!(words(&skill, "resource").await.as_deref(), Some("4321"));
}

#[tokio::test]
async fn get_or_refresh_async_expired_entries_count_toward_limits_async() {
    let shop = Shop::with(dynamic()).reads(|_| Ok(text_for(1000, "")));
    shop.next("resources/read", Ok(text_for(1000, "0123456789")));
    let skill = one(&limited(&shop, 1, 10)).await;
    assert!(words(&skill, "first").await.is_some());
    shop.wait(1000);
    let reason = document_failure(&skill, "second").await;
    assert!(reason.contains("limit of 1 entries"), "{reason}");
}

#[tokio::test]
async fn get_or_refresh_async_parallel_reads_of_different_keys_share_limits_async() {
    let gate = Gate::new();
    let door = gate.clone();
    let shop = Shop::with(dynamic());
    drop(shop.fake.clone().on_async("resources/read", move |_| {
        let door = door.clone();
        async move {
            door.pass().await;
            Ok(text_for(1000, "0123456789"))
        }
    }));
    let skill = one(&limited(&shop, 3, 30)).await;
    let read = |index: usize| {
        let skill = Arc::clone(&skill);
        tokio::spawn(async move { document(&skill, &format!("file-{index}")).await.is_ok() })
    };
    let reads: Vec<_> = (0..8).map(read).collect();
    for _ in 0..8 {
        gate.arrival().await;
    }
    gate.open();
    let mut kept = Vec::new();
    for (index, read) in reads.into_iter().enumerate() {
        if soon(read).await.unwrap() {
            kept.push(index);
        }
    }
    settle().await;
    assert_eq!((kept.len(), shop.read().len()), (3, 8));
    for index in kept {
        assert!(soon(read(index)).await.unwrap());
    }
    assert_eq!(shop.read().len(), 8);
}
