//! What a file must be so that the model gets it.

use agent_framework_mcp::McpError;
use serde_json::{Value, json};

use crate::kit::{
    CHECKLIST, ICON, ICON_BYTES, INTERNAL, INVALID_PARAMS, NOT_FOUND, ROOT, SKILL, Shop, TEXT,
    aged, blob, bytes, code, contents, data, difference, document, document_failure, dynamic,
    entry, entry_with, file, load, load_failure, look, one, other_version, text, with,
    with_checklist, with_icon, words,
};

const GUIDE: &str = "references/checklist.md";

#[tokio::test]
async fn manifest_resources_find_entry_uses_ordinal_uri_lookup() {
    let shop = Shop::with(entry());
    let skill = shop.skill().await;
    for (name, is_there) in [
        (GUIDE, true),
        ("references/Checklist.md", false),
        ("missing.md", false),
    ] {
        assert_eq!(words(&skill, name).await.is_some(), is_there, "{name}");
    }
    assert_eq!(shop.read(), [CHECKLIST]);
}

#[tokio::test]
async fn get_content_async_resource_list_finds_instructions_by_exact_uri_async() {
    let nested = format!("{ROOT}nested/SKILL.md");
    let files = json!([file(&nested, "Nested instructions."), file(SKILL, TEXT)]);
    let shop = Shop::with(with(entry(), "/resources", files)).reads(|uri| {
        Ok(text(if uri == SKILL {
            TEXT
        } else {
            "Nested instructions."
        }))
    });
    let skill = shop.skill().await;
    assert_eq!(load(&skill).await.unwrap(), TEXT);
    let found = words(&skill, "nested/SKILL.md").await;
    assert_eq!(found.as_deref(), Some("Nested instructions."));
    assert_eq!(shop.read(), [SKILL, &nested]);
}

/// A server whose list agrees with this `SKILL.md`.
fn agreed(content: &str) -> Shop {
    let answer = text(content);
    Shop::with(entry_with(ROOT, content)).reads(move |_| Ok(answer.clone()))
}

#[tokio::test]
async fn get_content_async_empty_content_matching_manifest_throws_invalid_frontmatter_without_caching_async()
 {
    let shop = agreed("");
    let skill = shop.skill().await;
    let first = load_failure(&skill).await;
    let start = format!("SKILL.md resource '{SKILL}' contains invalid frontmatter");
    assert!(first.starts_with(&start), "{first}");
    assert_eq!(load_failure(&skill).await, first);
    assert_eq!(shop.read().len(), 2);
}

#[tokio::test]
async fn get_content_async_multiple_content_blocks_throws_without_caching_async() {
    let binary = blob(TEXT.as_bytes(), "text/markdown")["contents"][0].clone();
    let parts = [json!({"text": TEXT}), binary];
    for first in &parts {
        for second in &parts {
            let shop = Shop::with(entry());
            shop.next("resources/read", Ok(contents(json!([first, second]))));
            let skill = shop.skill().await;
            let reason = load_failure(&skill).await;
            let expected = "exactly one text or binary content block";
            assert!(
                reason.contains(expected) && reason.contains(SKILL),
                "{reason}"
            );
            for _ in 0..2 {
                assert_eq!(load(&skill).await.unwrap(), TEXT);
            }
            assert_eq!(shop.read().len(), 2);
        }
    }
}

#[tokio::test]
async fn get_content_async_mismatched_frontmatter_throws_without_caching_async() {
    for (name, description, place) in [
        ("other-skill", "Convert units.", "/name"),
        ("unit-converter", "Different instructions.", "/description"),
        ("unit-converter", "convert units.", "/description"),
        ("unit-converter", "\" Convert units. \"", "/description"),
        ("unit-converter", "\"\"", "/description"),
    ] {
        let content = format!("---\nname: {name}\ndescription: {description}\n---\nInstructions.");
        let shop = agreed(&content);
        let skill = shop.skill().await;
        for _ in 0..2 {
            let reason = load_failure(&skill).await;
            for part in [
                SKILL,
                "advertised metadata",
                &format!("JSON pointer '{place}'"),
            ] {
                assert!(reason.contains(part), "{reason}");
            }
        }
        assert_eq!(shop.read().len(), 2);
        assert_eq!(skill.frontmatter().name(), "unit-converter");
        assert_eq!(skill.frontmatter().description(), "Convert units.");
    }
}

#[tokio::test]
async fn get_content_async_invalid_or_mismatched_frontmatter_throws_without_caching_async() {
    let long = format!("\ncompatibility: {}\n---\n", "a".repeat(501));
    for (content, reason) in [
        (
            TEXT.replace("\n---\n", &long),
            "JSON pointer '/compatibility'",
        ),
        (
            "Instructions without frontmatter.".to_owned(),
            "contains invalid frontmatter",
        ),
    ] {
        let shop = agreed(&content);
        let skill = shop.skill().await;
        for _ in 0..2 {
            let found = load_failure(&skill).await;
            assert!(found.contains(reason), "{found}");
        }
        assert_eq!(shop.read().len(), 2);
    }
}

#[tokio::test]
async fn get_content_async_after_verification_failure_retries_and_caches_verified_content_async() {
    for wrong in [
        "Invalid frontmatter.".to_owned(),
        TEXT.replace("Convert units.", "Changed."),
    ] {
        let shop = Shop::with(entry());
        shop.next("resources/read", Ok(text(&wrong)));
        let skill = shop.skill().await;
        load_failure(&skill).await;
        for _ in 0..2 {
            assert_eq!(load(&skill).await.unwrap(), TEXT);
        }
        assert_eq!(shop.read().len(), 2);
    }
}

#[tokio::test]
async fn get_resource_async_resource_not_found_returns_null_without_caching_async() {
    for listed in [entry(), dynamic()] {
        let shop = Shop::with(listed);
        let error = McpError::rpc(NOT_FOUND, "Resource unavailable.");
        shop.next("resources/read", Err(error));
        let catalog = shop.catalog();
        let skill = one(&catalog).await;
        assert_eq!(words(&skill, GUIDE).await, None);
        assert_eq!(words(&skill, GUIDE).await.as_deref(), Some("Checklist."));
        one(&catalog).await;
        assert_eq!((shop.read().len(), shop.gets()), (2, 0));
    }
}

#[tokio::test]
async fn get_content_async_read_failure_propagates_async() {
    for listed in [entry(), dynamic()] {
        for expected in [NOT_FOUND, INTERNAL] {
            let shop = Shop::with(listed.clone())
                .reads(move |_| Err(McpError::rpc(expected, "Read failed.")));
            let error = load(&shop.skill().await).await.unwrap_err();
            assert_eq!(code(&error), Some(expected));
        }
    }
}

#[tokio::test]
async fn get_resource_async_read_failure_propagates_async() {
    for expected in [INTERNAL, INVALID_PARAMS] {
        let shop = Shop::with(entry())
            .reads(move |_| Err(McpError::rpc(expected, "Resource unavailable.")));
        let error = document(&shop.skill().await, GUIDE).await.unwrap_err();
        assert_eq!(code(&error), Some(expected));
    }
}

#[tokio::test]
async fn get_resource_async_text_content_reuses_verified_text_across_reads_async() {
    let content = "\n\u{e9}\u{1f600}\n";
    let shop = Shop::with(with_checklist(content)).reads(move |_| Ok(text(content)));
    let skill = shop.skill().await;
    let resource = skill.resource(GUIDE).await.unwrap().unwrap();
    for _ in 0..2 {
        let read = resource.read(agent_framework_core::ToolContext::default());
        assert_eq!(crate::support::text(&read.await.unwrap()), content);
    }
    assert_eq!(shop.read().len(), 1);
}

#[tokio::test]
async fn get_resource_async_binary_content_reuses_verified_data_across_reads_async() {
    let shop = Shop::with(entry()).reads(|_| Ok(blob(&ICON_BYTES, "image/png")));
    let skill = shop.skill().await;
    let resource = skill.resource("assets/icon.bin").await.unwrap().unwrap();
    for _ in 0..2 {
        let read = resource.read(agent_framework_core::ToolContext::default());
        let expected = (ICON_BYTES.to_vec(), "image/png".to_owned());
        assert_eq!(data(&read.await.unwrap()), expected);
    }
    assert_eq!(shop.read().len(), 1);
}

#[tokio::test]
async fn get_resource_async_binary_content_preserves_metadata_async() {
    let answer = blob(&ICON_BYTES, "image/png");
    let answer = with(answer, "/contents/0/uri", json!("skill://other/icon.bin"));
    let answer = with(answer, "/contents/0/_meta", json!({"source": "server"}));
    let shop = Shop::with(entry()).reads(move |_| Ok(answer.clone()));
    let skill = shop.skill().await;
    let found = document(&skill, "assets/icon.bin").await.unwrap().unwrap();
    assert_eq!(data(&found), (ICON_BYTES.to_vec(), "image/png".to_owned()));
    let properties = &found[0].additional_properties;
    assert_eq!(properties["_meta"], json!({"source": "server"}));
}

#[tokio::test]
async fn get_resource_async_empty_blob_returns_binary_content_async() {
    let shop = Shop::with(with_icon([])).reads(|_| Ok(blob(&[], "application/octet-stream")));
    let (bytes, media_type) = bytes(&shop.skill().await, "assets/icon.bin").await;
    assert!(bytes.is_empty());
    assert_eq!(media_type, "application/octet-stream");
}

#[tokio::test]
async fn get_content_async_integrity_failure_retries_and_caches_only_verified_content_async() {
    for is_longer in [false, true] {
        let shop = Shop::with(entry());
        let changed = if is_longer {
            format!("{TEXT}\nChanged.")
        } else {
            TEXT.replace("Instructions.", "Changed text.")
        };
        shop.next("resources/read", Ok(text(&changed)));
        let skill = shop.skill().await;
        let reason = load_failure(&skill).await;
        let expected = difference(is_longer);
        assert!(
            reason.contains(expected) && reason.contains(SKILL),
            "{reason}"
        );
        for _ in 0..2 {
            assert_eq!(load(&skill).await.unwrap(), TEXT);
        }
        assert_eq!(shop.read().len(), 2);
    }
}

#[tokio::test]
async fn get_resource_async_integrity_failure_throws_without_returning_content_async() {
    for is_longer in [false, true] {
        let changed = other_version("Checklist.", is_longer);
        for answer in [
            text(&changed),
            blob(changed.as_bytes(), "application/octet-stream"),
        ] {
            let shop = Shop::with(entry()).reads(move |_| Ok(answer.clone()));
            let skill = shop.skill().await;
            let reason = document_failure(&skill, GUIDE).await;
            let expected = difference(is_longer);
            assert!(
                reason.contains(expected) && reason.contains(CHECKLIST),
                "{reason}"
            );
            assert_eq!(document_failure(&skill, GUIDE).await, reason);
            assert_eq!(shop.read().len(), 2);
        }
    }
}

#[tokio::test]
async fn get_content_async_utf8_content_uses_byte_count_async() {
    let content = format!("{TEXT}\n\u{e9}\u{1f600}\r\n");
    assert_eq!(
        load(&agreed(&content).skill().await).await.unwrap(),
        content
    );

    let characters = json!(content.chars().count());
    let listed = with(entry_with(ROOT, &content), "/resources/0/size", characters);
    let shop = Shop::with(listed).reads(move |_| Ok(text(&content)));
    let reason = load_failure(&shop.skill().await).await;
    assert!(reason.contains("byte size"), "{reason}");
}

#[tokio::test]
async fn get_resource_async_utf8_content_verifies_text_and_decoded_blob_async() {
    let content = "\u{e9}\u{1f600}\r\n";
    let shop = Shop::with(with_checklist(content)).reads(move |_| Ok(text(content)));
    let read = look(&shop.skill().await, false).await.unwrap();
    assert_eq!(read, content);
    let shop = Shop::with(with_checklist(content))
        .reads(move |_| Ok(blob(content.as_bytes(), "text/plain")));
    let read = bytes(&shop.skill().await, GUIDE).await;
    assert_eq!(read, (content.as_bytes().to_vec(), "text/plain".to_owned()));
}

#[tokio::test]
async fn get_resource_async_missing_content_throws_even_when_empty_file_is_listed_async() {
    let shop = Shop::with(entry()).reads(|_| Ok(contents(json!([]))));
    let reason = document_failure(&shop.skill().await, "empty.txt").await;
    let is_named = reason.contains(&format!("{ROOT}empty.txt"));
    assert!(
        reason.contains("returned no content") && is_named,
        "{reason}"
    );
}

#[tokio::test]
async fn get_resource_async_invalid_base64_throws_without_returning_content_async() {
    for encoded in ["%invalid%", "=", "AAAA===="] {
        let answer = contents(json!([{"blob": encoded}]));
        let answer = aged(answer, Value::from(1000));
        let shop = Shop::with(entry()).reads(move |_| Ok(answer.clone()));
        let reason = document_failure(&shop.skill().await, "assets/icon.bin").await;
        let is_named = reason.contains(ICON);
        assert!(reason.contains("invalid base64") && is_named, "{reason}");
    }
}
