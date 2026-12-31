//! A skill of a server that does not list the files.

use serde_json::{Value, json};

use agent_framework_mcp::McpError;

use crate::kit::{
    CHECKLIST, ICON, INTERNAL, INVALID_PARAMS, NOT_FOUND, ROOT, SKILL, Shop, TEXT, aged, all, blob,
    by_person, bytes, code, contents, document, document_failure, dynamic, limits, load,
    load_failure, look, one, person, text, text_for, with, without, words,
};

const GUIDE: &str = "references/guide.md";

#[tokio::test]
async fn dynamic_skill_reads_only_requested_instructions_and_resources_async() {
    let shop = Shop::with(dynamic()).reads(|uri| {
        Ok(match uri {
            SKILL => text(TEXT),
            ICON => blob(&[1, 2, 3], "application/octet-stream"),
            _ => text("Read references/next.md."),
        })
    });
    let catalog = shop.catalog();
    let skill = one(&catalog).await;
    assert!(shop.read().is_empty());
    assert_eq!(load(&skill).await.unwrap(), TEXT);
    assert_eq!(shop.read(), [SKILL]);
    let guide = words(&skill, "references\\guide.md").await;
    assert_eq!(guide.as_deref(), Some("Read references/next.md."));
    assert_eq!(bytes(&skill, "assets/icon.bin").await.0, [1, 2, 3]);
    assert_eq!(shop.read(), [SKILL, &format!("{ROOT}{GUIDE}"), ICON]);
    one(&catalog).await;
    assert_eq!(shop.gets(), 0);
}

#[tokio::test]
async fn dynamic_skill_unsafe_or_instruction_resource_name_does_not_read_async() {
    let shop = Shop::with(dynamic());
    let skill = shop.skill().await;
    for name in [
        "../escape.md",
        "%252e%252e/escape.md",
        "references\\..\\..\\escape.md",
        "/etc/passwd",
        "https://example.com/escape.md",
        "references/guide.md?value=%00",
        "SKILL.md",
        "./SKILL.md",
        "././SKILL.md",
        "%53KILL.md",
        "%2553KILL.md",
        "%2e%2fSKILL.md",
        ".\\SKILL.md",
        "SKILL.md?version=1",
        "SKILL.md#instructions",
    ] {
        assert!(words(&skill, name).await.is_none(), "{name}");
    }
    assert!(shop.read().is_empty());
}

#[tokio::test]
async fn dynamic_skill_supporting_resource_preserves_requested_uri_async() {
    for name in [
        "references/SKILL.md",
        "references/%53KILL.md",
        "./references/guide.md?version=1",
    ] {
        let shop = Shop::with(dynamic()).reads(|_| Ok(text("Supporting content.")));
        let words = words(&shop.skill().await, name).await;
        assert_eq!(words.as_deref(), Some("Supporting content."));
        assert_eq!(shop.read(), [format!("{ROOT}{name}")]);
    }
}

#[tokio::test]
async fn dynamic_skill_expired_content_accepts_changes_without_manifest_refresh_async() {
    for is_text in [true, false] {
        for ttl in [json!(1000), Value::Null, json!(0), json!(-1)] {
            let old = crate::kit::original(crate::kit::place(is_text));
            let new = format!("{old}\nChanged.");
            let answer = new.clone();
            let shop = Shop::with(dynamic()).reads(move |_| Ok(text(&answer)));
            shop.next("resources/read", Ok(text_for(ttl.clone(), old)));
            let catalog = shop.catalog();
            let skill = one(&catalog).await;
            assert_eq!(look(&skill, is_text).await.unwrap(), old);
            if ttl == 1000 {
                shop.wait(999);
                assert_eq!(look(&skill, is_text).await.unwrap(), old);
                shop.wait(1);
            }
            assert_eq!(look(&skill, is_text).await.unwrap(), new);
            assert_eq!(shop.read().len(), 2);
            one(&catalog).await;
            assert_eq!(shop.gets(), 0);
        }
    }
}

#[tokio::test]
async fn dynamic_skill_invalid_frontmatter_is_rejected_and_not_cached_async() {
    for content in [
        "Instructions without frontmatter.",
        "---\nname: unit-converter\ndescription: Changed.\n---\nInstructions.",
        "---\nname: unit-converter\ndescription: Convert units.\nfuture-field: changed\n---\nInstructions.",
    ] {
        let shop = Shop::with(dynamic());
        shop.next("resources/read", Ok(text(content)));
        let catalog = shop.catalog();
        let skill = one(&catalog).await;
        load_failure(&skill).await;
        for _ in 0..2 {
            assert_eq!(load(&skill).await.unwrap(), TEXT);
        }
        one(&catalog).await;
        assert_eq!((shop.read().len(), shop.gets()), (2, 0));
    }
}

#[tokio::test]
async fn dynamic_skill_resource_size_limit_uses_byte_count_async() {
    let bytes = blob(&[0; 5], "application/octet-stream");
    for answer in [text("12345"), text("\u{e9}\u{e9}\u{e9}"), bytes] {
        let shop = Shop::with(dynamic()).reads(move |_| Ok(answer.clone()));
        let catalog = shop.catalog().limits(limits(|limits| limits.bytes = 4));
        let catalog = catalog.unwrap();
        let reason = document_failure(&one(&catalog).await, "file").await;
        assert!(
            reason.contains("maximum allowed size (4 bytes)"),
            "{reason}"
        );
        one(&catalog).await;
        assert_eq!(shop.gets(), 0);
    }
}

#[tokio::test]
async fn dynamic_skill_invalid_resource_response_is_rejected_async() {
    let part = json!({"text": TEXT});
    for answer in [
        contents(json!([])),
        contents(json!([part, part])),
        blob(&[1], "text/markdown"),
    ] {
        let shop = Shop::with(dynamic()).reads(move |_| Ok(answer.clone()));
        let catalog = shop.catalog();
        load_failure(&one(&catalog).await).await;
        one(&catalog).await;
        assert_eq!(shop.gets(), 0);
    }
}

#[tokio::test]
async fn dynamic_skill_private_resource_requires_cache_isolation_async() {
    let shop =
        Shop::with(dynamic()).reads(|_| Ok(with(text(TEXT), "/cacheScope", json!("private"))));
    let reason = load_failure(&shop.skill().await).await;
    assert!(
        reason.contains("private") && reason.contains("cache_key"),
        "{reason}"
    );

    let catalog = by_person(shop.catalog());
    let skills = agent_framework_skills::SkillsSource::skills(&catalog, &person("A")).await;
    assert_eq!(load(&skills.unwrap()[0]).await.unwrap(), TEXT);
}

#[tokio::test]
async fn dynamic_skill_read_failure_propagates_without_caching_async() {
    for expected in [INVALID_PARAMS, INTERNAL] {
        let shop = Shop::with(dynamic()).reads(|_| Ok(text("Available now.")));
        shop.next(
            "resources/read",
            Err(McpError::rpc(expected, "Read failed.")),
        );
        let catalog = shop.catalog();
        let skill = one(&catalog).await;
        let error = document(&skill, GUIDE).await.unwrap_err();
        assert_eq!(code(&error), Some(expected));
        let found = words(&skill, GUIDE).await;
        assert_eq!(found.as_deref(), Some("Available now."));
        one(&catalog).await;
        assert_eq!((shop.read().len(), shop.gets()), (2, 0));
    }
}

#[tokio::test]
async fn dynamic_skill_expired_read_failure_does_not_return_stale_content_async() {
    for failure in [NOT_FOUND, INTERNAL] {
        let shop = Shop::with(dynamic()).reads(|_| Ok(text_for(1000, "Updated.")));
        shop.next("resources/read", Ok(text_for(1000, "Original.")));
        shop.next(
            "resources/read",
            Err(McpError::rpc(failure, "Read failed.")),
        );
        let catalog = shop.catalog();
        let skill = one(&catalog).await;
        let first = document(&skill, GUIDE).await.unwrap().unwrap();
        shop.wait(1000);
        let second = document(&skill, GUIDE).await;
        if failure == NOT_FOUND {
            assert_eq!(second.unwrap(), None);
        } else {
            assert_eq!(code(&second.unwrap_err()), Some(failure));
        }
        assert_eq!(words(&skill, GUIDE).await.as_deref(), Some("Updated."));
        assert_eq!(crate::support::text(&first), "Original.");
        one(&catalog).await;
        assert_eq!((shop.read().len(), shop.gets()), (3, 0));
    }
}

#[tokio::test]
async fn dynamic_skill_resource_count_limit_includes_instructions_async() {
    let shop = Shop::with(dynamic());
    let skill = shop.skill().await;
    load(&skill).await.unwrap();
    for index in 1..512 {
        let name = format!("references/file-{index}.md");
        assert!(words(&skill, &name).await.is_some());
    }
    let reason = document_failure(&skill, "references/one-too-many.md").await;
    assert!(reason.contains("limit of 512 entries"), "{reason}");
    assert!(words(&skill, "references/file-1.md").await.is_some());
    assert_eq!(shop.read().len(), 513);
}

#[tokio::test]
async fn dynamic_skill_resource_size_limit_applies_to_combined_text_and_binary_content_async() {
    let shop = Shop::with(dynamic()).reads(|uri| {
        Ok(if uri == ICON {
            let five = blob(&[1, 2, 3, 4, 5], "application/octet-stream");
            aged(without(five, "/ttlMs"), 1000)
        } else {
            text_for(1000, "1")
        })
    });
    shop.next("resources/read", Ok(text_for(1000, "123456")));
    let catalog = shop.catalog().limits(limits(|limits| limits.bytes = 10));
    let skill = one(&catalog.unwrap()).await;
    assert!(look(&skill, false).await.is_ok());
    let reason = document_failure(&skill, "assets/icon.bin").await;
    assert!(reason.contains("total size limit of 10"), "{reason}");
    // The new text has 1 byte in place of 6, so there is room.
    shop.wait(1000);
    assert_eq!(look(&skill, false).await.unwrap(), "1");
    assert_eq!(bytes(&skill, "assets/icon.bin").await.0, [1, 2, 3, 4, 5]);
    assert_eq!(shop.read(), [CHECKLIST, ICON, CHECKLIST, ICON]);
    assert_eq!(all(&shop.catalog()).await.len(), 1);
}
