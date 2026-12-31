//! Formats, names and limits of archives, seen from the outside.

use super::support::{
    ARCHIVE_SKILL_MD, archive_entry, archive_server, archive_server_with, one, read_text, skills,
    skills_of, source, zip, zip_of,
};
use crate::support::record::Recorder;

const MANIFEST: (&str, &[u8]) = ("SKILL.md", ARCHIVE_SKILL_MD.as_bytes());

/// The lines of the log for an archive that gives no skill.
async fn refused(url: &str, archive: &[u8], media_type: &str) -> String {
    let mut entry = archive_entry();
    entry["url"] = url.into();
    let (recorder, _guard) = Recorder::start();
    let fake = archive_server_with(&entry, archive, media_type);
    assert!(skills(&fake).await.is_empty());
    recorder.warnings().join("\n")
}

/// True when these bytes were read as a ZIP file.
async fn is_zip(archive: &[u8], media_type: &str, url: &str) -> bool {
    let line = refused(url, archive, media_type).await;
    let is_unknown = line.contains("unsupported archive media type");
    assert!(is_unknown || line.contains("Failed to extract"), "{line}");
    !is_unknown
}

/// Why an archive with these files gives no skill.
async fn why(files: &[(&str, &[u8])], max_files: usize, max_bytes: usize) -> String {
    let (recorder, _guard) = Recorder::start();
    let source = source(&archive_server(&zip(files)));
    let source = source
        .max_archive_files(max_files)
        .max_unpacked_bytes(max_bytes);
    assert!(skills_of(&source).await.is_empty());
    recorder.warnings().join("\n")
}

#[tokio::test]
async fn test_detect_format_from_magic_bytes() {
    assert!(!is_zip(b"\x1f\x8b\x08\x00", "", "skill://a").await);
    assert!(is_zip(b"PK\x03\x04rest", "", "skill://a").await);
}

#[tokio::test]
async fn test_detect_format_from_media_type() {
    assert!(is_zip(b"xx", "application/zip", "skill://a").await);
    assert!(!is_zip(b"xx", "application/x-tar", "skill://a").await);
    assert!(!is_zip(b"xx", "application/gzip", "skill://a").await);
}

#[tokio::test]
async fn test_detect_format_from_url_suffix() {
    assert!(is_zip(b"xx", "", "skill://a.zip").await);
    assert!(!is_zip(b"xx", "", "skill://a.tgz").await);
    assert!(!is_zip(b"xx", "", "skill://a.tar").await);
}

#[tokio::test]
async fn test_detect_format_unknown() {
    assert!(!is_zip(b"xx", "text/plain", "skill://a.bin").await);
}

#[tokio::test]
async fn test_unknown_format_is_rejected() {
    let line = refused("skill://a.bin", b"xx", "text/plain").await;
    assert!(line.contains("unsupported archive media type 'text/plain'"));
}

#[tokio::test]
async fn test_normalize_member_name_rejects_traversal() {
    for name in ["../evil.md", "..\\evil.md", "a/../../evil.md"] {
        let line = why(&[MANIFEST, (name, b"x")], 20, 1024).await;
        assert!(line.contains("escape"), "{name}: {line}");
    }
    // The last two have another name in the archive than in the skill. The first three are no files.
    let archive = zip(&[
        MANIFEST,
        ("", b""),
        ("/", b""),
        (".", b""),
        ("/etc/passwd.md", b"no root"),
        ("refs\\./doc.md", b"usual"),
        ("ok/file.md", b"ok"),
    ]);
    let skill = one(&archive_server(&archive)).await;
    let members = skill.as_file_skill().unwrap().members();
    let resources = members.resources().iter();
    let names: Vec<_> = resources.map(|resource| resource.name()).collect();
    assert_eq!(names, ["etc/passwd.md", "ok/file.md", "refs/doc.md"]);
}

#[tokio::test]
async fn test_zip_slip_member_raises() {
    let files = [MANIFEST, ("safe.md", b"ok"), ("../evil.md", b"pwned")];
    assert!(why(&files, 20, 1024 * 1024).await.contains("escape"));
}

#[tokio::test]
async fn test_leading_slash_member_is_neutralized() {
    let archive = zip(&[MANIFEST, ("/abs/file.md", b"data")]);
    let skill = one(&archive_server(&archive)).await;
    let found = read_text(&*skill, "abs/file.md").await;
    assert_eq!(found.as_deref(), Some("data"));
}

#[tokio::test]
async fn test_file_count_limit_is_enforced() {
    let files = [MANIFEST, ("b.md", b"b"), ("c.md", b"c")];
    assert!(why(&files, 2, 1024 * 1024).await.contains("file count"));
}

#[tokio::test]
async fn test_duplicate_members_count_toward_file_limit() {
    let files: [(&str, &[u8]); 2] = [("reference.md", b"First."), ("reference.md", b"Second.")];
    assert!(why(&files, 1, 1024 * 1024).await.contains("file count"));
}

#[tokio::test]
async fn test_duplicate_normalized_path_rejects_archive() {
    let files = [
        MANIFEST,
        ("reference.md", b"First."),
        ("./reference.md", b"Second."),
    ];
    let line = why(&files, 20, 1024 * 1024).await;
    assert!(line.contains("Duplicate archive member"), "{line}");
}

#[tokio::test]
async fn test_case_variants_are_extracted_as_is() {
    // Both files come out. The skill refuses them later, because the model could find only one.
    let files = [
        MANIFEST,
        ("reference.md", b"First."),
        ("REFERENCE.md", b"Second."),
    ];
    let line = why(&files, 20, 1024 * 1024).await;
    assert!(line.contains("differ only by case"), "{line}");
    assert!(!line.contains("Failed to extract"));
}

#[tokio::test]
async fn test_distinct_lowercase_resource_names_are_preserved() {
    let (recorder, _guard) = Recorder::start();
    let archive = zip(&[
        MANIFEST,
        ("stra\u{df}e.md", b"First."),
        ("STRASSE.md", b"Second."),
    ]);
    let skill = one(&archive_server(&archive)).await;
    for (name, content) in [("stra\u{df}e.md", "First."), ("strasse.md", "Second.")] {
        assert_eq!(read_text(&*skill, name).await.as_deref(), Some(content));
    }
    assert!(recorder.warnings().is_empty());
}

#[tokio::test]
async fn test_distinct_trailing_dot_names_are_preserved() {
    let (recorder, _guard) = Recorder::start();
    let archive = zip(&[
        MANIFEST,
        ("reference.md", b"First."),
        ("reference.md.", b"Second."),
    ]);
    let skill = one(&archive_server(&archive)).await;
    let found = read_text(&*skill, "reference.md").await;
    assert_eq!(found.as_deref(), Some("First."));
    assert!(recorder.warnings().is_empty());
}

#[tokio::test]
async fn test_uncompressed_size_limit_is_enforced() {
    // The archive is much smaller than what comes out of it.
    let big = vec![b'x'; 100_000];
    let archive = zip(&[MANIFEST, ("big.md", &big)]);
    assert!(archive.len() < 2000);
    let line = why(&[MANIFEST, ("big.md", &big)], 20, 2000).await;
    assert!(line.contains("uncompressed size"), "{line}");
    assert_eq!(
        skills(&archive_server(&zip_of(ARCHIVE_SKILL_MD)))
            .await
            .len(),
        1
    );
}
