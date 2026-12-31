//! Reads the files of a skill.

use serde_json::json;

use crate::kit::{
    CHECKLIST, ICON, ICON_BYTES, ROOT, SKILL, Shop, TEXT, blob, bytes, contents, document, entry,
    entry_at, load, load_failure, text, words,
};

#[tokio::test]
async fn get_skills_async_resource_metadata_returns_readable_skill_async() {
    let shop = Shop::with(entry());
    let skill = shop.skill().await;
    assert_eq!(load(&skill).await.unwrap(), TEXT);
    let words = words(&skill, "references/checklist.md").await;
    assert_eq!(words.as_deref(), Some("Checklist."));
    assert_eq!(shop.read(), [SKILL, CHECKLIST]);
}

#[tokio::test]
async fn get_content_async_lazy_and_origin_bound_preserves_scheme_async() {
    for root in [
        "skill://unit-converter/",
        "skill://acme/unit-converter/",
        "github://owner/repo/skills/unit-converter/",
        "custom:skills/unit-converter/",
        "custom:unit-converter/",
    ] {
        let shop = Shop::with(entry_at(root));
        let skill = shop.skill().await;
        assert!(shop.read().is_empty());
        assert_eq!(load(&skill).await.unwrap(), TEXT);
        assert_eq!(load(&skill).await.unwrap(), TEXT);
        assert_eq!(shop.read(), [format!("{root}SKILL.md")]);
        assert_eq!(skill.frontmatter().license, None);
    }
}

#[tokio::test]
async fn get_content_async_blob_skill_md_throws_async() {
    for bytes in [&[0xff][..], TEXT.as_bytes()] {
        let answer = blob(bytes, "text/markdown");
        let shop = Shop::with(entry()).reads(move |_| Ok(answer.clone()));
        assert_eq!(
            load_failure(&shop.skill().await).await,
            format!("The MCP server returned no text content for SKILL.md resource '{SKILL}'.")
        );
    }
}

#[tokio::test]
async fn get_content_async_empty_skill_md_throws_async() {
    for answer in [contents(json!([])), text("")] {
        let shop = Shop::with(entry()).reads(move |_| Ok(answer.clone()));
        load_failure(&shop.skill().await).await;
    }
}

#[tokio::test]
async fn get_resource_async_manifest_file_returns_text_or_binary_async() {
    let shop = Shop::with(entry()).reads(|uri| {
        Ok(match uri {
            ICON => blob(&ICON_BYTES, "application/octet-stream"),
            CHECKLIST => text("Checklist."),
            _ => text(""),
        })
    });
    let catalog = shop.catalog();
    for name in ["references/checklist.md", "references\\checklist.md"] {
        // A search gives the same files again, so each name asks the server only when the file is not known.
        let skill = crate::kit::one(&catalog).await;
        assert_eq!(words(&skill, name).await.as_deref(), Some("Checklist."));
    }
    let skill = crate::kit::one(&catalog).await;
    let (data, media_type) = bytes(&skill, "assets/icon.bin").await;
    assert_eq!(data, ICON_BYTES);
    assert_eq!(media_type, "application/octet-stream");
    // An empty file is there and has nothing to say.
    let empty = document(&skill, "empty.txt").await.unwrap().unwrap();
    assert!(empty.is_empty());
    assert_eq!(shop.read(), [CHECKLIST, ICON, &format!("{ROOT}empty.txt")]);
}

#[tokio::test]
async fn get_resource_async_null_or_whitespace_name_throws_without_reading_async() {
    let shop = Shop::with(entry());
    let skill = shop.skill().await;
    // As in Python, a blank name is a file that is not there. .NET has an error for it.
    for name in ["", " ", "\t\r\n"] {
        assert!(words(&skill, name).await.is_none());
    }
    assert!(shop.read().is_empty());
}

#[tokio::test]
async fn get_content_async_text_block_does_not_require_uri_match_async() {
    let answer = contents(json!([{"uri": "skill://other/SKILL.md", "text": TEXT}]));
    let shop = Shop::with(entry()).reads(move |_| Ok(answer.clone()));
    assert_eq!(load(&shop.skill().await).await.unwrap(), TEXT);
}

#[tokio::test]
async fn get_resource_async_text_block_does_not_require_uri_match_async() {
    let part = json!([{"uri": "skill://other/checklist.md", "text": "Checklist."}]);
    let shop = Shop::with(entry()).reads(move |_| Ok(contents(part.clone())));
    let skill = shop.skill().await;
    let words = words(&skill, "references/checklist.md").await;
    assert_eq!(words.as_deref(), Some("Checklist."));
}
