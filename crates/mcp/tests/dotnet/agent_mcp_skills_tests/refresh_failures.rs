//! A server that fails while a skill is loaded again.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, atomic::AtomicBool};

use agent_framework_mcp::McpError;
use serde_json::{Value, json};

use crate::kit::{
    INTERNAL, INVALID_PARAMS, NOT_FOUND, OTHER_ROOT, ROOT, Shop, TEXT, all, blob, code, contents,
    entry, entry_at, entry_of, entry_with, find, got, limits, list_for, load, load_failure,
    look_well, one, refused, text, text_for, with, without,
};

fn updated() -> String {
    format!("{TEXT}\nUpdated.")
}

#[tokio::test]
async fn get_skills_async_frontmatter_verification_failure_does_not_queue_refresh_async() {
    for content in [
        TEXT.replace("name: unit-converter", "name: other-skill"),
        TEXT.replace("Convert units.", "Different description."),
        "Instructions without frontmatter.".to_owned(),
    ] {
        let listed = entry_with(ROOT, &content);
        let shop =
            Shop::new(list_for(10_000, [listed])).reads(move |_| Ok(text_for(1000, &content)));
        let catalog = shop.catalog();
        for _ in 0..2 {
            let reason = load_failure(&one(&catalog).await).await;
            assert!(reason.contains("frontmatter"), "{reason}");
        }
        one(&catalog).await;
        assert_eq!((shop.lists(), shop.gets()), (1, 0));
    }
}

#[tokio::test]
async fn get_skills_async_verification_failure_skill_missing_removes_only_that_skill_async() {
    for code in [INVALID_PARAMS, NOT_FOUND] {
        let shop = Shop::new(list_for(10_000, [entry(), entry_at(OTHER_ROOT)]))
            .on("skills/get", move |_| {
                Err(McpError::rpc(code, "Skill not found."))
            });
        shop.next("resources/read", Ok(text(&updated())));
        let catalog = shop.catalog();
        let original = all(&catalog).await;
        load_failure(&original[0]).await;
        let left = one(&catalog).await;
        look_well(&left, true).await;
        let other = format!("{OTHER_ROOT}SKILL.md");
        assert_eq!(shop.read().last(), Some(&other));
        one(&catalog).await;
        assert_eq!((shop.lists(), shop.gets()), (1, 1));
    }
}

#[tokio::test]
async fn get_skills_async_resource_request_failure_does_not_queue_refresh_async() {
    for (error, expected) in [
        (McpError::rpc(INTERNAL, "Read unavailable."), Some(INTERNAL)),
        (
            McpError::rpc(INVALID_PARAMS, "Unknown resource."),
            Some(INVALID_PARAMS),
        ),
        (McpError::Other("The link failed.".into()), None),
    ] {
        for is_known in [false, true] {
            let failure = error.clone();
            let shop = Shop::new(list_for(10_000, [entry()])).reads(move |_| Err(failure.clone()));
            let catalog = shop.catalog();
            let skill = one(&catalog).await;
            if is_known {
                shop.next("resources/read", Ok(text_for(1000, TEXT)));
                look_well(&skill, true).await;
                shop.wait(1000);
            }
            let found = load(&skill).await.unwrap_err();
            assert_eq!(code(&found), expected);
            one(&catalog).await;
            let reads = usize::from(is_known) + 1;
            assert_eq!(shop.read().len(), reads);
            assert_eq!((shop.lists(), shop.gets()), (1, 0));
        }
    }
}

#[tokio::test]
async fn get_skills_async_invalid_resource_response_does_not_queue_refresh_async() {
    let part = json!({"text": TEXT});
    for answer in [
        contents(json!([])),
        contents(json!([part, part])),
        contents(json!([{"blob": "%invalid%"}])),
        blob(TEXT.as_bytes(), "text/markdown"),
        text(&format!("{TEXT}{}", "x".repeat(15))),
    ] {
        for is_known in [false, true] {
            let wrong = answer.clone();
            let shop = Shop::new(list_for(10_000, [entry()])).reads(move |_| Ok(wrong.clone()));
            // As large as all files of the list.
            let limit = TEXT.len() + 14;
            let catalog = shop.catalog();
            let catalog = catalog.limits(limits(|limits| limits.bytes = limit));
            let catalog = catalog.unwrap();
            let skill = one(&catalog).await;
            if is_known {
                shop.next("resources/read", Ok(text_for(1000, TEXT)));
                look_well(&skill, true).await;
                shop.wait(1000);
            }
            load_failure(&skill).await;
            one(&catalog).await;
            assert_eq!((shop.lists(), shop.gets()), (1, 0));
            assert_eq!(shop.read().len(), usize::from(is_known) + 1);
        }
    }
}

#[tokio::test]
async fn get_skills_async_verification_refresh_failure_retains_pending_work_async() {
    let good = || got(entry_with(ROOT, &updated()), 10_000);
    let change = |place: &str, value: Value| Ok(with(good(), place, value));
    for failure in [
        Err(McpError::Other("Refresh unavailable.".into())),
        Err(McpError::rpc(INTERNAL, "Server failed.")),
        Ok(without(good(), "/skill")),
        change("/skill", Value::Null),
        change("/resultType", json!("input_required")),
        change("/skill", entry_at(OTHER_ROOT)),
        change("/skill/frontmatter/name", json!("invalid_name")),
        change("/skill/frontmatter/compatibility", json!("a".repeat(501))),
        change("/skill/frontmatter/compatibility", json!(true)),
        change("/skill/resources/0/digest", json!("invalid")),
        change("/skill/resources/0/size", json!(16_777_217)),
        change("/skill/resources", json!([])),
        change("/skill/resources", json!("unknown")),
        change("/ttlMs", json!("1000")),
    ] {
        let shop = Shop::new(list_for(10_000, [entry()]))
            .reads(|_| Ok(text_for(1000, &updated())))
            .on("skills/get", move |_| Ok(good()));
        shop.next("skills/get", failure);
        let catalog = shop.catalog();
        let original = one(&catalog).await;
        load_failure(&original).await;
        refused(&catalog).await;
        load_failure(&original).await;
        let refreshed = one(&catalog).await;
        assert_eq!(load(&refreshed).await.unwrap(), updated());
        one(&catalog).await;
        let calls = (shop.lists(), shop.gets(), shop.read().len());
        assert_eq!(calls, (1, 2, 3));
    }
}

#[tokio::test]
async fn get_skills_async_verification_refresh_batch_failure_does_not_publish_partial_updates_async()
 {
    for is_removed in [false, true] {
        let (is_failing, gets) = (Arc::new(AtomicBool::new(true)), AtomicUsize::new(0));
        let switch = Arc::clone(&is_failing);
        let shop = Shop::new(list_for(10_000, [entry(), entry_at(OTHER_ROOT)]))
            .reads(|_| Ok(text_for(1000, &updated())))
            .on("skills/get", move |params| {
                let is_failing = switch.load(Ordering::SeqCst);
                if gets.fetch_add(1, Ordering::SeqCst) == 1 && is_failing {
                    return Err(McpError::Other("The second one failed.".into()));
                }
                if is_failing && is_removed {
                    return Err(McpError::rpc(INVALID_PARAMS, "Skill removed."));
                }
                let skill = entry_of(params["uri"].as_str().unwrap(), &updated());
                Ok(got(skill, if is_failing { 0 } else { 10_000 }))
            });
        let catalog = shop.catalog();
        for skill in &all(&catalog).await {
            load_failure(skill).await;
        }
        assert!(find(&catalog).await.is_err());
        shop.wait(1);
        is_failing.store(false, Ordering::SeqCst);
        for _ in 0..2 {
            assert_eq!(all(&catalog).await.len(), 2);
            assert_eq!((shop.lists(), shop.gets()), (1, 4));
        }
    }
}
