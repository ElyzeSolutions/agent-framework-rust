//! The digest of an archive in the list.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use agent_framework_core::Clock;
use agent_framework_mcp::McpError;
use agent_framework_skills::{CachingSkillsSource, SkillsSource as _, SkillsSourceContext};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::support::{
    ARCHIVE, ARCHIVE_SKILL_MD, INDEX, ZIP, archive_entry, archive_server, archive_server_with,
    blob, index, names, read_text, reads, server, sha256, skill_entry, skills, skills_of, source,
    zip, zip_of,
};
use crate::support::fake::FakeServer;
use crate::support::record::Recorder;

/// A server with the archive and this digest.
fn with_digest(digest: Value, archive: &[u8]) -> FakeServer {
    let mut entry = archive_entry();
    entry["digest"] = digest;
    archive_server_with(&entry, archive, ZIP)
}

fn digest_of(archive: &[u8]) -> Value {
    format!("sha256:{}", sha256(archive)).into()
}

fn zeros() -> String {
    format!("sha256:{}", "0".repeat(64))
}

#[tokio::test]
async fn test_valid_archive_loads() {
    let archive = zip(&[
        ("SKILL.md", ARCHIVE_SKILL_MD.as_bytes()),
        ("references/guide.md", b"Verified resource."),
    ]);
    let servers = [
        archive_server(&archive),
        with_digest(Value::Null, &archive),
        with_digest(digest_of(&archive), &archive),
    ];
    for fake in servers {
        let skills = skills(&fake).await;
        assert_eq!(names(&skills), ["packaged-skill"]);
        let content = skills[0].content().await.unwrap();
        assert!(content.contains("Instructions from an archive."));
        let resource = read_text(&*skills[0], "references/guide.md").await;
        assert_eq!(resource.as_deref(), Some("Verified resource."));
    }
}

#[tokio::test]
async fn test_invalid_digest_skips_before_extraction() {
    let a = |count| "a".repeat(count);
    let digests = [
        json!(""),
        json!(" "),
        json!("0".repeat(64)),
        json!(format!("sha256:{}", a(63))),
        json!(format!("sha256:{}", a(65))),
        json!(format!("sha256:{}", "g".repeat(64))),
        json!(format!("sha256:{}", "A".repeat(64))),
        json!(format!("SHA256:{}", a(64))),
        json!(format!(" sha256:{}", a(64))),
        json!(format!("sha256:{}\n", a(64))),
        json!(format!("sha512:{}", a(128))),
        json!(123),
        json!(false),
        json!([]),
        json!({"value": "untrusted"}),
    ];
    // The file is no ZIP file. The line in the log shows that nobody looked into it.
    for digest in digests {
        let (recorder, _guard) = Recorder::start();
        let fake = with_digest(digest.clone(), b"PK\x03\x04invalid");
        assert!(skills(&fake).await.is_empty(), "{digest}");
        let warnings = recorder.warnings();
        assert_eq!(warnings.len(), 1);
        let expected = "Skipping skill 'packaged-skill': archive digest must be";
        assert!(warnings[0].starts_with(expected), "{warnings:?}");
        assert!(!recorder.everything().contains(ARCHIVE));
    }
}

#[tokio::test]
async fn test_mismatched_digest_skips_before_extraction() {
    let original = zip_of(ARCHIVE_SKILL_MD);
    let changed = "Substituted instructions.";
    let changed = ARCHIVE_SKILL_MD.replace("Instructions from an archive.", changed);
    let archive = zip_of(&changed);
    let digests = [
        "0".repeat(64),
        sha256(&original),
        sha256(STANDARD.encode(&archive).as_bytes()),
        sha256(changed.as_bytes()),
    ];
    for digest in digests {
        let (recorder, _guard) = Recorder::start();
        let fake = with_digest(format!("sha256:{digest}").into(), &archive);
        assert!(skills(&fake).await.is_empty());
        let expected =
            "Skipping skill 'packaged-skill': archive digest does not match downloaded content";
        assert_eq!(recorder.warnings(), [expected]);
        let all = recorder.everything();
        for secret in [digest.as_str(), "Substituted instructions.", ARCHIVE] {
            assert!(!all.contains(secret), "{all}");
        }
        assert_eq!(reads(&fake), [INDEX, ARCHIVE]);
    }
}

#[tokio::test]
async fn test_rejected_entry_does_not_hide_valid_archive() {
    let rejected_url = "skill://archives/rejected-skill.zip";
    let archive = zip_of(ARCHIVE_SKILL_MD);
    let rejected = ARCHIVE_SKILL_MD.replace("name: packaged-skill", "name: rejected-skill");
    let rejected = zip_of(&rejected);
    for digest in [json!(zeros()), json!(""), json!(123)] {
        let mut wrong = archive_entry();
        wrong["name"] = "rejected-skill".into();
        wrong["url"] = rejected_url.into();
        wrong["digest"] = digest;
        let mut good = archive_entry();
        good["digest"] = digest_of(&archive);
        let fake = server([
            (INDEX, index(json!([wrong, good]))),
            (ARCHIVE, blob(&archive, ZIP)),
            (rejected_url, blob(&rejected, ZIP)),
        ]);
        assert_eq!(names(&skills(&fake).await), ["packaged-skill"]);
    }
}

#[tokio::test]
async fn test_size_guard_runs_before_hashing() {
    let archive = zip_of(ARCHIVE_SKILL_MD);
    // The digest is wrong too. The line in the log shows which check came first.
    let (recorder, _guard) = Recorder::start();
    let source = source(&with_digest(zeros().into(), &archive));
    let source = source.max_archive_bytes(archive.len() - 1);
    assert!(skills_of(&source).await.is_empty());
    let warnings = recorder.warnings();
    assert!(warnings[0].contains("maximum allowed size"), "{warnings:?}");
}

#[tokio::test]
async fn test_matching_digest_does_not_bypass_archive_guards() {
    let manifest = ("SKILL.md", ARCHIVE_SKILL_MD.as_bytes());
    let renamed = ARCHIVE_SKILL_MD.replace("name: packaged-skill", "name: another-skill");
    let two = zip(&[manifest, ("extra.md", b"Extra resource.")]);
    let cases = [
        (b"PK\x03\x04invalid".to_vec(), 20, 1_000_000),
        (b"\x1f\x8b".to_vec(), 20, 1_000_000),
        (
            zip(&[manifest, ("../escape.md", b"Outside skill.")]),
            20,
            1_000_000,
        ),
        (two, 1, 1_000_000),
        (zip(&[manifest]), 20, 1),
        (zip_of(&renamed), 20, 1_000_000),
    ];
    for (archive, files, bytes) in cases {
        let source = source(&with_digest(digest_of(&archive), &archive));
        let source = source.max_archive_files(files).max_unpacked_bytes(bytes);
        assert!(skills_of(&source).await.is_empty());
    }
}

#[tokio::test]
async fn test_verification_applies_to_all_archive_type_spellings() {
    let archive = zip_of(ARCHIVE_SKILL_MD);
    for kind in ["archive", "ARCHIVE", " Archive "] {
        for (digest, count) in [(json!(zeros()), 0), (digest_of(&archive), 1)] {
            let mut entry = archive_entry();
            entry["type"] = kind.into();
            entry["digest"] = digest;
            let fake = archive_server_with(&entry, &archive, ZIP);
            assert_eq!(skills(&fake).await.len(), count, "{kind}");
        }
    }
}

#[tokio::test]
async fn test_skill_md_digest_does_not_change_lazy_discovery() {
    for digest in [json!(zeros()), json!(123)] {
        let mut entry = skill_entry();
        entry["digest"] = digest;
        let fake = server([(INDEX, index(json!([entry])))]);
        let skills = skills(&fake).await;
        assert_eq!(names(&skills), ["unit-converter"]);
        assert!(skills[0].as_file_skill().is_none());
        assert_eq!(reads(&fake), [INDEX]);
    }
}

/// A clock that stands still until the test moves it.
struct TestClock(Mutex<Instant>);

impl Clock for TestClock {
    fn now(&self) -> Instant {
        *self.0.lock().unwrap()
    }

    fn wall(&self) -> SystemTime {
        SystemTime::UNIX_EPOCH
    }
}

#[tokio::test]
async fn test_cache_refresh_handles_verification_and_transport_failures() {
    let archive = zip_of(ARCHIVE_SKILL_MD);
    let tampered = ARCHIVE_SKILL_MD.replace("Instructions", "Substituted instructions");
    let tampered = zip_of(&tampered);
    let context = SkillsSourceContext::default();
    for is_lost in [false, true] {
        let fake = with_digest(digest_of(&archive), &archive);
        let clock = Arc::new(TestClock(Mutex::new(Instant::now())));
        let shared: Arc<dyn Clock> = Arc::<TestClock>::clone(&clock);
        let minute = Duration::from_mins(1);
        let source = CachingSkillsSource::new(source(&fake));
        let source = source.with_refresh_interval(minute).with_clock(shared);
        for _ in 0..2 {
            assert_eq!(skills_of(&source).await.len(), 1);
        }
        assert_eq!(reads(&fake), [INDEX, ARCHIVE]);

        let mut entry = archive_entry();
        entry["digest"] = digest_of(&archive);
        fake.next("resources/read", Ok(index(json!([entry]))));
        let answer = if is_lost {
            Err(McpError::Lost)
        } else {
            Ok(blob(&tampered, ZIP))
        };
        fake.next("resources/read", answer);
        *clock.0.lock().unwrap() += minute;
        if is_lost {
            let result = source.skills(&context).await;
            let error = result.err().unwrap();
            assert_eq!(error.downcast_ref(), Some(&McpError::Lost));
            // The failure is not kept.
            assert_eq!(skills_of(&source).await.len(), 1);
            assert_eq!(reads(&fake).len(), 6);
        } else {
            for _ in 0..2 {
                assert!(skills_of(&source).await.is_empty());
            }
            assert_eq!(reads(&fake).len(), 4);
        }
    }
}
