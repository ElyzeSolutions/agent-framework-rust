//! Two files that nobody could tell apart. Only the skill with them is left out.

use serde_json::json;

use super::support::{
    ARCHIVE, ARCHIVE_SKILL_MD, INDEX, ZIP, archive_entry, archive_server, archive_server_with,
    blob, index, names, one, read_text, server, sha256, skill_entry, skills, skills_of, source,
    zip,
};
use crate::support::fake::FakeServer;
use crate::support::record::Recorder;

const MANIFEST: (&str, &[u8]) = ("SKILL.md", ARCHIVE_SKILL_MD.as_bytes());

/// A server with the archive and a good skill before it.
fn with_neighbour(archive: &[u8]) -> FakeServer {
    server([
        (INDEX, index(json!([skill_entry(), archive_entry()]))),
        (ARCHIVE, blob(archive, ZIP)),
    ])
}

#[tokio::test]
async fn test_colliding_resources_reject_skill_and_warn() {
    let aliases = [
        "refs/policy.md",
        ".//refs//policy.md",
        "refs\\policy.md",
        "refs/./policy.md",
        "/refs/policy.md",
        "refs/POLICY.md",
        "REFS\\POLICY.MD",
    ];
    let all = 0..8_u8;
    let cases = aliases
        .iter()
        .flat_map(|alias| all.clone().map(move |bits| (*alias, bits)));
    for (alias, bits) in cases {
        let [alias_first, is_identical, has_digest] = [1, 2, 4].map(|bit| bits & bit != 0);
        let mut files = [
            MANIFEST,
            ("refs/", b""),
            ("refs/policy.md", b"First resource."),
            (alias, b"Substituted resource."),
            (".//refs//other.md", b"Unaffected resource."),
        ];
        if alias_first {
            (files[2].0, files[3].0) = (files[3].0, files[2].0);
        }
        if is_identical {
            files[3].1 = files[2].1;
        }
        let archive = zip(&files);
        let mut entry = archive_entry();
        if has_digest {
            entry["digest"] = format!("sha256:{}", sha256(&archive)).into();
        }
        let (recorder, _guard) = Recorder::start();
        let source = source(&archive_server_with(&entry, &archive, ZIP));
        for _ in 0..2 {
            assert!(skills_of(&source).await.is_empty(), "{alias}");
        }
        let warnings = recorder.warnings();
        assert_eq!(warnings.len(), 2);
        let is_named = |line: &String| line.contains("'packaged-skill'");
        assert!(warnings.iter().all(is_named), "{warnings:?}");
    }
}

#[tokio::test]
async fn test_duplicate_skill_md_rejects_skill_and_warns() {
    let other = ARCHIVE_SKILL_MD.replace("name: packaged-skill", "name: other-skill");
    for alias in [".//SKILL.md", "/SKILL.md"] {
        for (first, second) in [(alias, "SKILL.md"), ("SKILL.md", alias)] {
            let archive = zip(&[
                (first, ARCHIVE_SKILL_MD.as_bytes()),
                (second, other.as_bytes()),
                ("reference.md", b"Unaffected resource."),
            ]);
            let (recorder, _guard) = Recorder::start();
            assert!(skills(&archive_server(&archive)).await.is_empty());
            let warnings = recorder.warnings();
            assert_eq!(warnings.len(), 1);
            assert!(warnings[0].contains("Failed to extract archive"));
        }
    }
}

#[tokio::test]
async fn test_case_variant_manifests_skip_only_affected_skill() {
    let other = ARCHIVE_SKILL_MD.replace("Instructions from an archive.", "Other instructions.");
    let pairs = [
        ("SKILL.md", "skill.md"),
        ("SKILL.md", "Skill.MD"),
        ("nested/SKILL.md", "nested/skill.md"),
        ("nested/SKILL.md", "NESTED/SKILL.md"),
    ];
    for (manifest, variant) in pairs {
        let mut files = [
            (manifest, ARCHIVE_SKILL_MD.as_bytes()),
            (variant, other.as_bytes()),
        ];
        for _ in 0..2 {
            files.reverse();
            let (recorder, _guard) = Recorder::start();
            let skills = skills(&with_neighbour(&zip(&files))).await;
            assert_eq!(names(&skills), ["unit-converter"]);
            let warnings = recorder.warnings();
            assert_eq!(warnings.len(), 1);
            assert!(warnings[0].contains("'packaged-skill'"));
            assert!(warnings[0].contains("SKILL.md paths that differ only by case"));
        }
    }
}

#[tokio::test]
async fn test_manifests_in_distinct_directories_are_not_case_variants() {
    for (manifest, other) in [
        ("SKILL.md", "nested/skill.md"),
        ("a/SKILL.md", "b/skill.md"),
    ] {
        let content = ARCHIVE_SKILL_MD.as_bytes();
        let archive = zip(&[(manifest, content), (other, content)]);
        let skill = one(&archive_server(&archive)).await;
        assert_eq!(skill.frontmatter().name(), "packaged-skill");
    }
}

#[tokio::test]
async fn test_collision_does_not_skip_other_skills() {
    for duplicate in ["./reference.md", "REFERENCE.md"] {
        let archive = zip(&[
            MANIFEST,
            ("reference.md", b"First."),
            (duplicate, b"Second."),
        ]);
        let (recorder, _guard) = Recorder::start();
        let skills = skills(&with_neighbour(&archive)).await;
        assert_eq!(names(&skills), ["unit-converter"]);
        assert!(recorder.warnings()[0].contains("'packaged-skill'"));
    }
}

#[tokio::test]
async fn test_distinct_resource_paths_load_with_case_insensitive_lookup() {
    let archive = zip(&[
        MANIFEST,
        ("reference.md", b"Root resource."),
        ("REFERENCE.MD/nested.md", b"Nested resource."),
        ("refs/one.md", b"One."),
        ("REFS/two.md", b"Two."),
    ]);
    let skill = one(&archive_server(&archive)).await;
    for (name, content) in [
        ("REFERENCE.MD", "Root resource."),
        ("reference.md/NESTED.MD", "Nested resource."),
        ("REFS/ONE.MD", "One."),
        ("refs/two.md", "Two."),
    ] {
        assert_eq!(read_text(&*skill, name).await.as_deref(), Some(content));
    }
}
