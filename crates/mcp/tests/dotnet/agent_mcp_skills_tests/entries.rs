//! What a skill of the list must look like.

use serde_json::{Value, json};

use crate::kit::{
    ROOT, SKILL, Shop, TEXT, all, contents, document_failure, entry, file, limits, list, load,
    load_failure, one, refused, text, with, without, words,
};
use crate::support::record::Recorder;

/// The reason why a list with this skill is refused. The server gets no other request.
async fn refused_entry(entry: Value) -> String {
    let shop = Shop::new(list([entry]));
    let reason = refused(&shop.catalog()).await;
    assert_eq!(shop.fake.methods(), ["skills/list"]);
    reason
}

#[tokio::test]
async fn get_skills_async_invalid_entry_throws_async() {
    let front = |json: Value| ("frontmatter", json);
    let files = |json: Value| ("resources", json);
    let compatible = |value: Value| {
        front(
            json!({"name": "unit-converter", "description": "Convert units.", "compatibility": value}),
        )
    };
    for (field, value) in [
        ("uri", json!(null)),
        ("uri", json!("skill://other/SKILL.md")),
        ("uri", json!("relative/SKILL.md")),
        ("uri", json!("unit-converter/SKILL.md")),
        front(json!(null)),
        front(json!([])),
        front(json!("metadata")),
        front(json!({})),
        front(json!({"name": "unit-converter"})),
        front(json!({"description": "Convert units."})),
        front(json!({"name": null, "description": "Convert units."})),
        front(json!({"name": 42, "description": "Convert units."})),
        front(json!({"name": "INVALID", "description": "Description."})),
        front(json!({"name": "unit-converter", "description": null})),
        front(json!({"name": "unit-converter", "description": false})),
        compatible(json!(42)),
        compatible(json!(true)),
        compatible(json!({})),
        compatible(json!([])),
        files(json!(null)),
        files(json!(false)),
        files(json!("other")),
        files(json!("Dynamic")),
        files(json!({})),
        files(json!([null])),
        files(json!([42])),
        files(json!([[]])),
        files(json!([{}])),
        files(json!([{"uri": null}])),
        files(json!([{"uri": 42}])),
        files(json!([{"uri": true}])),
    ] {
        refused_entry(with(entry(), &format!("/{field}"), value)).await;
    }
}

#[tokio::test]
async fn get_skills_async_invalid_frontmatter_reports_validation_reason_async() {
    for (field, length, reason) in [
        ("name", 0, "Skill name cannot be empty."),
        ("name", 65, "Must be 64 characters or fewer"),
        ("description", 0, "Skill description cannot be empty."),
        ("description", 1025, "Must be 1024 characters or fewer."),
        (
            "compatibility",
            501,
            "Skill compatibility must be 500 characters or fewer.",
        ),
    ] {
        let value = json!("a".repeat(length));
        let entry = with(entry(), &format!("/frontmatter/{field}"), value);
        let text = refused_entry(entry).await;
        let start = format!("Skill '{SKILL}' has invalid frontmatter: ");
        assert!(text.starts_with(&start) && text.contains(reason), "{text}");
    }
}

#[tokio::test]
async fn get_skills_async_missing_entry_field_throws_async() {
    for field in ["uri", "frontmatter", "resources"] {
        let text = refused_entry(without(entry(), &format!("/{field}"))).await;
        assert!(text.contains(field), "{text}");
    }
}

#[tokio::test]
async fn get_skills_async_invalid_manifest_entry_throws_async() {
    for uri in [
        json!("skill://other/checklist.md"),
        json!("skill://unit-converter/../escape.md"),
        json!("skill://unit-converter/%252e%252e/escape.md"),
        json!("skill://unit-converter/"),
        json!(null),
    ] {
        refused_entry(with(entry(), "/resources/1/uri", uri)).await;
    }
}

#[tokio::test]
async fn get_skills_async_missing_resource_field_throws_async() {
    for index in [0, 1] {
        for field in ["uri", "digest", "size"] {
            let place = format!("/resources/{index}/{field}");
            let text = refused_entry(without(entry(), &place)).await;
            assert!(text.contains(field), "{text}");
        }
    }
}

/// The skill with another value for one field of the `SKILL.md` or of the checklist, and the address of this file.
fn changed_file(index: usize, field: &str, value: Value) -> (Value, String) {
    let entry = with(entry(), &format!("/resources/{index}/{field}"), value);
    let uri = entry["resources"][index]["uri"].as_str().unwrap().into();
    (entry, uri)
}

#[tokio::test]
async fn get_skills_async_invalid_digest_throws_before_reading_async() {
    let of = |start: &str, digit: &str| format!("{start}:{}", digit.repeat(64));
    for digest in [
        String::new(),
        "sha256:abc".into(),
        of("sha512", "a"),
        of("SHA256", "a"),
        of("sha256", "A"),
        of("sha256", "g"),
        of("sha256", "a") + "\n",
    ] {
        for index in [0, 1] {
            let (entry, uri) = changed_file(index, "digest", json!(digest));
            let text = refused_entry(entry).await;
            assert!(text.contains("digest") && text.contains(&uri), "{text}");
        }
    }
}

#[tokio::test]
async fn get_skills_async_negative_size_throws_async() {
    for index in [0, 1] {
        for size in [-1, i64::MIN] {
            let (entry, uri) = changed_file(index, "size", json!(size));
            let text = refused_entry(entry).await;
            let is_named = text.contains(&uri);
            assert!(text.contains("nonnegative size") && is_named, "{text}");
        }
    }
}

#[tokio::test]
async fn get_skills_async_oversized_resource_throws_without_reading_async() {
    for index in [0, 1] {
        for size in [16_777_217, i64::MAX] {
            let (entry, uri) = changed_file(index, "size", json!(size));
            let text = refused_entry(entry).await;
            let is_named = text.contains(&uri);
            assert!(
                text.contains("maximum allowed size (16777216 bytes)") && is_named,
                "{text}"
            );
        }
    }
}

#[tokio::test]
async fn get_skills_async_resource_limit_applies_to_combined_size_async() {
    for configured in [None, Some(200), Some(2_097_152)] {
        let limit = configured.unwrap_or(16_777_216);
        for excess in [0, 1] {
            // The icon has 4 bytes, and the empty file has none.
            let rest = limit - limit / 2 - 4 + excess;
            let entry = with(entry(), "/resources/0/size", json!(limit / 2));
            let entry = with(entry, "/resources/1/size", json!(rest));
            let shop = Shop::new(list([entry]));
            let catalog = shop.catalog();
            let catalog = catalog.limits(limits(|limits| limits.bytes = limit));
            let catalog = catalog.unwrap();
            if excess == 0 {
                one(&catalog).await;
            } else {
                let text = refused(&catalog).await;
                let expected = format!("maximum combined size ({limit} bytes)");
                assert!(text.contains(&expected), "{text}");
            }
        }
    }
}

#[tokio::test]
async fn get_skills_async_configured_resource_limit_is_applied_to_reads_async() {
    let limit = TEXT.len() + 14;
    let long = "x".repeat(limit + 1);
    let shop = Shop::with(entry()).reads(move |_| Ok(text(&long)));
    let catalog = shop.catalog();
    let catalog = catalog.limits(limits(|limits| limits.bytes = limit));
    let skill = one(&catalog.unwrap()).await;
    let expected = format!("maximum allowed size ({limit} bytes)");
    let reason = load_failure(&skill).await;
    assert!(reason.contains(&expected), "{reason}");
    let reason = document_failure(&skill, "references/checklist.md").await;
    assert!(reason.contains(&expected), "{reason}");
}

#[tokio::test]
async fn get_skills_async_raised_resource_limit_allows_larger_reads_async() {
    let long = "x".repeat(1_048_577);
    let listed = file("skill://unit-converter/references/checklist.md", &long);
    let answer = long.clone();
    let shop = Shop::with(with(entry(), "/resources/1", listed));
    let shop = shop.reads(move |_| Ok(text(&answer)));
    let catalog = shop.catalog();
    let catalog = catalog.limits(limits(|limits| limits.bytes = 2_097_152));
    let skill = one(&catalog.unwrap()).await;
    let read = words(&skill, "references/checklist.md").await;
    assert!(read.is_some_and(|read| read == long));
}

#[tokio::test]
async fn get_skills_async_unknown_fields_and_case_variants_are_ignored_async() {
    let mut entry = entry();
    for (place, value) in [
        ("/Uri", json!(null)),
        ("/Frontmatter", json!(false)),
        ("/Resources", json!(42)),
        ("/future-field", json!([1, 2])),
        ("/frontmatter/Name", json!(null)),
        ("/frontmatter/Description", json!(false)),
        ("/resources/1/Uri", json!(null)),
        ("/resources/1/Digest", json!(42)),
        ("/resources/1/Size", json!("ignored")),
    ] {
        entry = with(entry, place, value);
    }
    let mut listing = list([entry]);
    for (place, value) in [
        ("/ttlMs", json!(300_000)),
        ("/cacheScope", json!("public")),
        ("/NextCursor", json!("ignored-case-variant")),
        ("/ResultType", json!("unknown")),
        ("/future-field", json!(true)),
    ] {
        listing = with(listing, place, value);
    }
    let skill = Shop::new(listing).skill().await;
    assert_eq!(skill.frontmatter().name(), "unit-converter");
    assert_eq!(skill.frontmatter().description(), "Convert units.");
}

#[tokio::test]
async fn get_skills_async_invalid_instruction_uri_throws_before_skipping_async() {
    for uri in [
        json!(null),
        json!(42),
        json!("skill://other/SKILL.md"),
        json!("skill://unit-converter/../SKILL.md"),
    ] {
        refused_entry(with(entry(), "/resources/0/uri", uri)).await;
    }
}

#[tokio::test]
async fn get_skills_async_duplicate_manifest_uri_throws_without_reading_async() {
    let mut entry = entry();
    let files = entry["resources"].as_array_mut().unwrap();
    files.push(files[1].clone());
    let text = refused_entry(entry).await;
    assert!(text.contains("duplicate resource URI"), "{text}");
}

#[tokio::test]
async fn get_skills_async_instructions_manifest_entry_is_required_async() {
    for has_others in [false, true] {
        let mut without_text = entry();
        let files = without_text["resources"].as_array_mut().unwrap();
        files.remove(0);
        if !has_others {
            files.clear();
        }
        let mut with_text = without_text.clone();
        let files = with_text["resources"].as_array_mut().unwrap();
        files.insert(0, file(SKILL, TEXT));

        let text = refused_entry(without_text).await;
        assert!(text.contains("must include SKILL.md"), "{text}");

        let shop = Shop::with(with_text);
        let skill = shop.skill().await;
        assert!(words(&skill, "SKILL.md").await.is_none());
        assert!(shop.read().is_empty());
        assert_eq!(load(&skill).await.unwrap(), TEXT);
        assert_eq!(shop.read(), [SKILL]);
    }
}

#[tokio::test]
async fn get_content_async_block_scalar_matches_listing_returns_and_caches_content_async() {
    for (indicator, description) in [
        ("|", "Convert units.\n"),
        (">", "Convert units.\n"),
        ("|-", "Convert units."),
        (">-", "Convert units."),
        ("|+", "Convert units.\n\n"),
        (">+", "Convert units.\n\n"),
        ("|2-", "Convert units."),
        (">2-", "Convert units."),
        ("|2+", "Convert units.\n\n"),
        (">2+", "Convert units.\n\n"),
    ] {
        let (shop, content) = block(indicator, description);
        let skill = shop.skill().await;
        assert_eq!(load(&skill).await.unwrap(), content, "{indicator}");
        assert_eq!(load(&skill).await.unwrap(), content);
        assert_eq!(skill.frontmatter().description(), description);
        assert_eq!(shop.read(), [SKILL]);
    }
}

#[tokio::test]
async fn get_content_async_block_scalar_trailing_newlines_differ_from_listing_throws_async() {
    for (indicator, description) in [
        ("|", "Convert units."),
        (">", "Convert units."),
        ("|-", "Convert units.\n"),
        (">-", "Convert units.\n"),
        ("|+", "Convert units.\n"),
        (">+", "Convert units.\n"),
    ] {
        let (shop, _) = block(indicator, description);
        let text = load_failure(&shop.skill().await).await;
        assert!(text.contains("JSON pointer '/description'"), "{text}");
    }
}

/// A skill whose file has its description as a block.
fn block(indicator: &str, description: &str) -> (Shop, String) {
    let content = format!(
        "---\nname: unit-converter\ndescription: {indicator}\n  Convert units.\n\n---\nInstructions."
    );
    let entry = crate::kit::entry_with(ROOT, &content);
    let entry = with(entry, "/frontmatter/description", json!(description));
    let answer = content.clone();
    let shop = Shop::with(entry).reads(move |_| Ok(text(&answer)));
    (shop, content)
}

#[tokio::test]
async fn get_content_async_invalid_frontmatter_logs_parser_diagnostic_async() {
    let (recorder, _guard) = Recorder::start();
    let shop = Shop::with(crate::kit::entry_with(ROOT, "No frontmatter."))
        .reads(|_| Ok(text("No frontmatter.")));
    let skill = shop.skill().await;
    load_failure(&skill).await;
    let lines = recorder.lines(tracing::Level::ERROR);
    assert_eq!(lines.len(), 1);
    // An address can have private data, so the line has the name.
    assert!(lines[0].contains("unit-converter"), "{lines:?}");
    assert!(!lines[0].contains(SKILL), "{lines:?}");
}

#[tokio::test]
async fn get_resource_async_unsafe_or_unlisted_name_does_not_read_or_log_async() {
    let shop = Shop::with(entry());
    let skill = shop.skill().await;
    let (recorder, _guard) = Recorder::start();
    for name in [
        "../escape.md",
        "%252e%252e/escape.md",
        "/etc/passwd",
        "https://example.com/escape.md",
        "references/guide.md?value=%00",
        "not-listed.md",
    ] {
        assert!(words(&skill, name).await.is_none(), "{name}");
    }
    assert!(shop.read().is_empty());
    assert_eq!(recorder.everything(), "[] []");
}

#[tokio::test]
async fn get_resource_async_multiple_content_blocks_throws_async() {
    let parts = [json!({"text": "Checklist."}), json!({"blob": "Q2hlY2s="})];
    for first in &parts {
        for second in &parts {
            let answer = contents(json!([first, second]));
            let shop = Shop::with(entry()).reads(move |_| Ok(answer.clone()));
            let skill = shop.skill().await;
            let text = document_failure(&skill, "references/checklist.md").await;
            assert!(
                text.contains("exactly one text or binary content block"),
                "{text}"
            );
            assert!(text.contains(crate::kit::CHECKLIST), "{text}");
        }
    }
    assert!(all(&Shop::new(list([])).catalog()).await.is_empty());
}
