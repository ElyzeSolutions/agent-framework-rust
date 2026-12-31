//! The largest file that a skill can have.

use agent_framework_mcp::McpSkillCatalog;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::kit::{
    CHECKLIST, ICON, ROOT, SKILL, Shop, TEXT, blob, bytes, contents, document_failure, dynamic,
    entry_with, file, limits, load, load_failure, look, one, text, with,
};

const LIMIT: usize = 16 * 1024 * 1024;
const TOO_LARGE: &str = "maximum allowed size (16777216 bytes)";

fn small(shop: &Shop, bytes: usize) -> McpSkillCatalog {
    let catalog = shop.catalog();
    catalog
        .limits(limits(|limits| limits.bytes = bytes))
        .unwrap()
}

/// A skill with no other files than its `SKILL.md` and these.
fn only(files: impl IntoIterator<Item = Value>, content: &str) -> Value {
    let mut all = vec![file(SKILL, content)];
    all.extend(files);
    with(entry_with(ROOT, content), "/resources", json!(all))
}

#[tokio::test]
async fn get_content_async_resource_limit_enforces_exact_default_boundary_async() {
    for size in [LIMIT - 1, LIMIT, LIMIT + 1] {
        let content = format!("{TEXT}{}", "x".repeat(size - TEXT.len()));
        let is_good = size <= LIMIT;
        let listed = only([], if is_good { &content } else { TEXT });
        let answer = text(&content);
        let shop = Shop::with(listed).reads(move |_| Ok(answer.clone()));
        let skill = shop.skill().await;
        if is_good {
            assert_eq!(load(&skill).await.unwrap().len(), size);
        } else {
            let reason = load_failure(&skill).await;
            assert!(
                reason.contains(TOO_LARGE) && reason.contains(SKILL),
                "{reason}"
            );
        }
    }
}

#[tokio::test]
async fn get_resource_async_resource_limit_enforces_exact_default_boundary_async() {
    // A server with a list has a `SKILL.md` too, and the limit is for all files. So this one has no list.
    for size in [LIMIT - 1, LIMIT, LIMIT + 1] {
        for is_binary in [false, true] {
            let content = "x".repeat(size);
            let answer = if is_binary {
                blob(content.as_bytes(), "application/octet-stream")
            } else {
                text(&content)
            };
            let shop = Shop::with(dynamic()).reads(move |_| Ok(answer.clone()));
            let skill = shop.skill().await;
            let name = "references/checklist.md";
            if size > LIMIT {
                let reason = document_failure(&skill, name).await;
                let is_named = reason.contains(CHECKLIST);
                assert!(reason.contains(TOO_LARGE) && is_named, "{reason}");
            } else if is_binary {
                assert_eq!(bytes(&skill, name).await.0.len(), size);
            } else {
                assert_eq!(look(&skill, false).await.unwrap().len(), size);
            }
        }
    }
}

#[tokio::test]
async fn get_resource_async_text_limit_counts_utf8_bytes_async() {
    let content = "\u{e9}\n\u{1f600}";
    let shop = Shop::with(dynamic()).reads(move |_| Ok(text(content)));
    let skill = one(&small(&shop, 7)).await;
    assert_eq!(look(&skill, false).await.unwrap(), content);
    let skill = one(&small(&shop, 6)).await;
    let reason = document_failure(&skill, "references/checklist.md").await;
    assert!(
        reason.contains("maximum allowed size (6 bytes)"),
        "{reason}"
    );
}

#[tokio::test]
async fn get_resource_async_binary_limit_uses_decoded_size_async() {
    for length in 1..=4 {
        let shop = Shop::with(dynamic())
            .reads(move |_| Ok(blob(&vec![0; length], "application/octet-stream")));
        let skill = one(&small(&shop, length)).await;
        assert_eq!(bytes(&skill, "assets/icon.bin").await.0, vec![0; length]);
    }
}

#[tokio::test]
async fn get_resource_async_binary_limit_does_not_retain_encoded_size_buffer_async() {
    for (length, blank) in [
        (0, " "),
        (1, " "),
        (2, " "),
        (3, " "),
        (4, " "),
        (191, " "),
        (192, " "),
        (193, " "),
        (4, " \t\r\n"),
    ] {
        let content = vec![b' '; length];
        let digits = STANDARD.encode(&content);
        let mut encoded = blank.to_owned();
        for digit in digits.chars() {
            encoded.push(digit);
            encoded.push_str(blank);
        }
        encoded.push_str(&" ".repeat(1024 * 1024));
        let listed = only([file(ICON, &content)], TEXT);
        let answer = contents(json!([{"blob": encoded}]));
        let shop = Shop::with(listed).reads(move |_| Ok(answer.clone()));
        // The blanks do not count, so a small limit is enough.
        let skill = one(&small(&shop, TEXT.len() + length)).await;
        assert_eq!(bytes(&skill, "assets/icon.bin").await.0, content);
    }
}

#[tokio::test]
async fn get_content_async_oversized_response_retries_and_caches_only_verified_content_async() {
    let shop = Shop::with(only([], TEXT));
    shop.next("resources/read", Ok(text(&format!("{TEXT}x"))));
    let skill = one(&small(&shop, TEXT.len())).await;
    let reason = load_failure(&skill).await;
    assert!(reason.contains("maximum allowed size"), "{reason}");
    for _ in 0..2 {
        assert_eq!(load(&skill).await.unwrap(), TEXT);
    }
    assert_eq!(shop.read().len(), 2);
}
