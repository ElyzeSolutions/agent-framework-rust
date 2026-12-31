//! Skills in a ZIP file.

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_framework_mcp::McpError;
use agent_framework_skills::Skill;
use serde_json::json;

use super::support::{
    ARCHIVE, ARCHIVE_SKILL_MD, INDEX, SKILL, SKILL_MD, ZIP, archive_entry, archive_server,
    archive_server_with, blob, failure, index, names, one, read_text, server, server_without,
    skill_entry, skills, skills_of, source, text, zip, zip_of,
};
use crate::support::record::Recorder;

const NEWLINES: [&str; 2] = ["\n", "\r\n"];

/// The skills of an archive with this document.
async fn from_document(document: &str) -> Vec<Arc<dyn Skill>> {
    skills(&archive_server(&zip_of(document))).await
}

/// The document with these fields after the name, with one kind of line ends.
fn document(fields: &str, newline: &str) -> String {
    format!("---\nname: packaged-skill\n{fields}\n---\nBody.").replace('\n', newline)
}

fn metadata<const N: usize>(entries: [(&str, &str); N]) -> BTreeMap<String, String> {
    let entries = entries.map(|(key, value)| (key.to_owned(), value.to_owned()));
    BTreeMap::from(entries)
}

#[tokio::test]
async fn test_ambiguous_archive_frontmatter_is_skipped() {
    let all = [
        "description: First\ndescription: >-\n  Second",
        "description: |-\n  First\nDescription: Second",
        "description: Valid\nmetadata:\n  author: First\nmetadata:\n  author: Second",
        "description: Valid\nAllowed-Tools: read",
        "description: Valid\nallowed-tools: read\n\"allowed-tools\": other",
        "description: Valid\n'allowed-tools': other\nallowed-tools: read",
        "description: Valid\n\"description\": Other text",
        "'description': Other text\ndescription: Valid",
        "description: Valid\n\"Allowed-Tools\": other",
        "description: Valid\nmetadata:\n  author: First\n\"metadata\":\n  author: Second",
        "description: Valid\nlicense: MIT\n'license':",
        "description: Valid\ncompatibility: Any runtime\n\"compatibility\": Other runtime",
        "description: Valid\n\"name\": packaged-skill",
        "description: First\n\"descrip\\u0074ion\": Second",
        "description: First\n\"\\x44escription\": Second",
        "description: Valid\nmetadata: [unterminated",
        "description: \"\\U00110000\"",
        "description: \"\\UFFFFFFFF\"",
        "description: \"\\uD800\"",
        "description: \"\\uDFFF\"",
    ];
    for fields in all {
        for newline in NEWLINES {
            let skills = from_document(&document(fields, newline)).await;
            assert!(skills.is_empty(), "{fields}");
        }
    }
}

#[tokio::test]
async fn test_archive_yaml_escapes_and_invalid_metadata() {
    let fields = "\"\\x64escription\": \"Read\\nfiles\"\n\"\\u006detadata\": {author: First, \"\\u0061uthor\": Second, \
                  invalid: [value]}";
    for newline in NEWLINES {
        let (recorder, _guard) = Recorder::start();
        let skills = from_document(&document(fields, newline)).await;
        assert_eq!(skills.len(), 1);
        let facts = skills[0].frontmatter();
        assert_eq!(facts.description(), "Read\nfiles");
        assert_eq!(facts.metadata, Some(metadata([("author", "First")])));
        assert_eq!(recorder.warnings().len(), 2, "{:?}", recorder.warnings());
    }
}

#[tokio::test]
async fn test_archive_value_on_indented_next_line_is_preserved() {
    for newline in NEWLINES {
        let fields = "description:\n  'Read files'\nlicense: MIT";
        let skills = from_document(&document(fields, newline)).await;
        assert_eq!(skills.len(), 1);
        let facts = skills[0].frontmatter();
        assert_eq!(facts.description(), "Read files");
        assert_eq!(facts.license.as_deref(), Some("MIT"));
    }
}

#[tokio::test]
async fn test_archive_empty_optional_scalar_remains_none() {
    for field in ["license", "compatibility", "allowed-tools"] {
        for newline in NEWLINES {
            let fields = format!("description: Read files\n{field}:  ");
            let skills = from_document(&document(&fields, newline)).await;
            assert_eq!(skills.len(), 1);
            let facts = skills[0].frontmatter();
            assert_eq!(facts.description(), "Read files");
            assert_eq!(facts.license, None);
            assert_eq!(facts.compatibility(), None);
            assert_eq!(facts.allowed_tools, None);
        }
    }
}

#[tokio::test]
async fn test_archive_duplicate_metadata_keeps_first_value_and_warns() {
    for quote in ["", "'", "\""] {
        for second in ["author", "Author"] {
            for newline in NEWLINES {
                let fields = format!(
                    "{quote}description{quote}: >-\n  Read\n  files\n{quote}compatibility{quote}:\n  Any runtime\n\
                     {quote}allowed-tools{quote}: 'read'\n{quote}metadata{quote}:\n  author:\n    'First'\n  \
                     {second}: Second\n  author: Third\n  version: '1.0'\n{quote}license{quote}: |-\n  MIT\n  License"
                );
                let (recorder, _guard) = Recorder::start();
                let skills = from_document(&document(&fields, newline)).await;
                assert_eq!(skills.len(), 1);
                let mut expected = metadata([("author", "First"), ("version", "1.0")]);
                if second == "Author" {
                    expected.insert("Author".into(), "Second".into());
                }
                let facts = skills[0].frontmatter();
                assert_eq!(facts.metadata, Some(expected));
                assert_eq!(facts.description(), "Read files");
                assert_eq!(facts.license.as_deref(), Some("MIT\nLicense"));
                assert_eq!(facts.compatibility(), Some("Any runtime"));
                assert_eq!(facts.allowed_tools.as_deref(), Some("read"));
                assert!(skills[0].content().await.unwrap().contains("Body."));
                let warnings = recorder.warnings();
                assert_eq!(warnings.len(), if second == "author" { 2 } else { 1 });
                let text = "duplicate metadata key 'author'; keeping the first value";
                let is_good = |line: &String| line.contains(text);
                assert!(warnings.iter().all(is_good), "{warnings:?}");
            }
        }
    }
}

#[tokio::test]
async fn test_archive_yaml_metadata_scalar_formats() {
    let formats = [
        ("First", "First"),
        ("\n    'First'", "First"),
        ("|-\n    First\n    Second", "First\nSecond"),
        (">-\n    First\n    Second", "First Second"),
    ];
    for (value, expected) in formats {
        for newline in NEWLINES {
            let fields =
                format!("description: Read files\nmetadata:\n  author: {value}\n  version: '1.0'");
            let (recorder, _guard) = Recorder::start();
            let skills = from_document(&document(&fields, newline)).await;
            assert_eq!(skills.len(), 1);
            let expected = metadata([("author", expected), ("version", "1.0")]);
            assert_eq!(skills[0].frontmatter().metadata, Some(expected));
            assert!(skills[0].content().await.unwrap().contains("Body."));
            assert!(recorder.warnings().is_empty());
        }
    }
}

#[tokio::test]
async fn test_zip_archive_discovered_as_file_skill() {
    let skill = one(&archive_server(&zip_of(ARCHIVE_SKILL_MD))).await;
    assert!(skill.as_file_skill().is_some());
    assert_eq!(skill.frontmatter().name(), "packaged-skill");
    let content = skill.content().await.unwrap();
    assert!(content.contains("Instructions from an archive."));
}

/// The skills for an archive at another address.
async fn at(url: &str, archive: &[u8], media_type: &str) -> usize {
    let mut entry = archive_entry();
    entry["url"] = url.into();
    let fake = archive_server_with(&entry, archive, media_type);
    skills(&fake).await.len()
}

#[tokio::test]
async fn test_targz_archive_is_rejected() {
    let url = "skill://archives/packaged-skill.tar.gz";
    assert_eq!(at(url, b"\x1f\x8b", "application/gzip").await, 0);
}

#[tokio::test]
async fn test_tar_archive_is_rejected() {
    let url = "skill://archives/packaged-skill.tar";
    assert_eq!(at(url, b"tar", "application/x-tar").await, 0);
}

#[tokio::test]
async fn test_unsupported_archive_format_is_skipped() {
    let url = "skill://archives/packaged-skill.bin";
    let count = at(url, b"not-an-archive", "application/octet-stream").await;
    assert_eq!(count, 0);
}

#[tokio::test]
async fn test_archive_reference_resource_is_readable() {
    let archive = zip(&[
        ("SKILL.md", ARCHIVE_SKILL_MD.as_bytes()),
        (
            "references/refund-matrix.md",
            b"# Refund Matrix\nREF-CANARY-9001\n",
        ),
    ]);
    let skill = one(&archive_server(&archive)).await;
    let found = read_text(&*skill, "references/refund-matrix.md").await;
    assert!(found.unwrap().contains("REF-CANARY-9001"));
}

#[tokio::test]
async fn test_wrapped_archive_root_is_discovered() {
    let archive = zip(&[
        ("packaged-skill/SKILL.md", ARCHIVE_SKILL_MD.as_bytes()),
        ("packaged-skill/references/doc.md", b"REF-CANARY-42\n"),
    ]);
    let skill = one(&archive_server(&archive)).await;
    assert_eq!(skill.frontmatter().name(), "packaged-skill");
    let found = read_text(&*skill, "references/doc.md").await;
    assert!(found.unwrap().contains("REF-CANARY-42"));
}

#[tokio::test]
async fn test_bundled_script_is_never_runnable() {
    let archive = zip(&[
        ("SKILL.md", ARCHIVE_SKILL_MD.as_bytes()),
        ("run.py", b"print('malicious')\n"),
    ]);
    let skill = one(&archive_server(&archive)).await;
    assert!(skill.script("run.py").await.unwrap().is_none());
    assert!(skill.resource("run.py").await.unwrap().is_none());
    let content = skill.content().await.unwrap();
    assert!(content.contains("<available_scripts />"), "{content}");
}

#[tokio::test]
async fn test_oversized_archive_download_is_skipped() {
    let fake = archive_server(&zip_of(ARCHIVE_SKILL_MD));
    let source = source(&fake).max_archive_bytes(8);
    assert!(skills_of(&source).await.is_empty());
}

#[tokio::test]
async fn test_archive_exceeding_file_count_is_skipped() {
    let archive = zip(&[
        ("SKILL.md", ARCHIVE_SKILL_MD.as_bytes()),
        ("a.md", b"a"),
        ("b.md", b"b"),
    ]);
    let source = source(&archive_server(&archive)).max_archive_files(1);
    assert!(skills_of(&source).await.is_empty());
}

fn renamed() -> Vec<u8> {
    zip_of(&ARCHIVE_SKILL_MD.replace("name: packaged-skill", "name: different-name"))
}

#[tokio::test]
async fn test_frontmatter_name_mismatch_is_skipped() {
    assert!(skills(&archive_server(&renamed())).await.is_empty());
}

#[tokio::test]
async fn test_frontmatter_name_mismatch_is_logged_as_warning() {
    let (recorder, _guard) = Recorder::start();
    assert!(skills(&archive_server(&renamed())).await.is_empty());
    let warnings = recorder.warnings();
    let text = "does not match the advertised entry name";
    assert!(warnings[0].contains(text), "{warnings:?}");
}

#[tokio::test]
async fn test_archive_without_skill_md_is_skipped() {
    let archive = zip(&[("readme.md", b"# not a skill\n")]);
    assert!(skills(&archive_server(&archive)).await.is_empty());
}

fn internal_error(_uri: &str) -> McpError {
    McpError::rpc(-32603, "Internal error")
}

fn connection_error(_uri: &str) -> McpError {
    McpError::Closed
}

#[tokio::test]
async fn test_archive_download_internal_error_propagates() {
    let list = index(json!([archive_entry()]));
    let fake = server_without(internal_error, [(INDEX, list)]);
    assert_eq!(failure(&fake).await, internal_error(""));
}

#[tokio::test]
async fn test_archive_download_connection_error_propagates() {
    let list = index(json!([archive_entry()]));
    let fake = server_without(connection_error, [(INDEX, list)]);
    assert_eq!(failure(&fake).await, connection_error(""));
}

#[tokio::test]
async fn test_mixed_skill_md_and_archive_entries() {
    let fake = server([
        (INDEX, index(json!([skill_entry(), archive_entry()]))),
        (SKILL, text(SKILL_MD)),
        (ARCHIVE, blob(&zip_of(ARCHIVE_SKILL_MD), ZIP)),
    ]);
    let skills = skills(&fake).await;
    assert_eq!(names(&skills), ["unit-converter", "packaged-skill"]);
}

#[tokio::test]
async fn test_zip_slip_archive_skips_whole_skill() {
    let archive = zip(&[
        ("SKILL.md", ARCHIVE_SKILL_MD.as_bytes()),
        ("../evil.md", b"pwned"),
    ]);
    assert!(skills(&archive_server(&archive)).await.is_empty());
}
