//! Names of files, and writes in one step.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::{fs, io};

use agent_framework_agent::files::{MoveFile, is_safe_name, replace_file, safe_name};

use crate::identifiers::{COLLIDING, UNSAFE, safe};

fn name(id: &str) -> String {
    safe_name(id, "~scope-")
}

fn all() -> BTreeSet<String> {
    let known = COLLIDING.iter().chain(&UNSAFE);
    known.map(ToString::to_string).chain(safe()).collect()
}

#[test]
fn test_atomic_write_text_preserves_stream_initialization_error() {
    struct Refuse;
    impl MoveFile for Refuse {
        fn move_file(&self, _: &Path, _: &Path) -> io::Result<()> {
            Err(io::Error::other("unknown encoding"))
        }
    }
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("state.json");
    fs::write(&path, "original").unwrap();
    let error = replace_file(&path, b"replacement", &Refuse).unwrap_err();
    assert_eq!(error.to_string(), "unknown encoding");
    assert_eq!(fs::read_to_string(&path).unwrap(), "original");
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
}

#[test]
fn test_safe_identifiers_are_used_verbatim() {
    for id in safe() {
        assert!(is_safe_name(&id), "{id}");
        assert_eq!(name(&id), id);
    }
}

#[test]
fn test_unsafe_identifiers_are_encoded_not_rejected() {
    for id in UNSAFE {
        assert!(!is_safe_name(id), "{id}");
        assert!(name(id).starts_with("~scope-"), "{id}");
    }
}

#[test]
fn test_derivation_is_injective_over_colliding_identifiers() {
    let names: BTreeMap<_, _> = COLLIDING.iter().map(|id| (name(id), id)).collect();
    assert_eq!(names.len(), COLLIDING.len(), "{names:?}");
}

#[test]
fn test_derivation_is_injective_over_every_known_identifier() {
    let names: BTreeSet<_> = all().iter().map(|id| name(id)).collect();
    assert_eq!(names.len(), all().len());
}

#[test]
fn test_derivation_is_injective_on_case_insensitive_filesystems() {
    let names: BTreeSet<_> = all().iter().map(|id| name(id).to_lowercase()).collect();
    assert_eq!(names.len(), all().len());
}

#[test]
fn test_uppercase_identifiers_are_encoded_rather_than_lowercased() {
    assert_eq!(name("a"), "a");
    assert!(name("A").starts_with("~scope-"));
    assert_ne!(name("A").to_lowercase(), "a");
}

#[test]
fn test_encoded_segments_use_a_case_stable_alphabet() {
    for id in COLLIDING.iter().chain(&UNSAFE) {
        let name = name(id);
        let Some(code) = name.strip_prefix("~scope-") else {
            continue;
        };
        let is_known = |letter: char| matches!(letter, 'a'..='z' | '2'..='7');
        assert!(code.chars().all(is_known), "{id}: {name}");
    }
}

#[test]
fn test_unicode_normalization_forms_do_not_collide() {
    assert_ne!(name("caf\u{e9}"), name("cafe\u{301}"));
}

#[test]
fn test_segments_never_contain_path_separators() {
    for id in all() {
        assert!(!name(&id).contains(['/', '\\']), "{id}");
    }
}

#[test]
fn test_literal_namespace_cannot_collide_with_encoded_namespace() {
    assert!(!is_safe_name("~scope-mn2xg5dpnvsxeljugixq"));
    assert!(!name("customer-42").starts_with('~'));
    assert!(name("customer-42/").starts_with('~'));
}

#[test]
fn test_prefix_separates_components_for_the_same_identifier() {
    let id = "customer-42/";
    assert_ne!(safe_name(id, "~scope-"), safe_name(id, "~todo-"));
}

#[test]
fn test_long_identifiers_fall_back_to_a_digest_segment() {
    let name = name(&format!("customer-42/{}", "x".repeat(400)));
    assert!(name.starts_with("~scope-sha256-"));
    assert!(name.len() <= 180);
}

#[test]
fn test_digest_segments_are_collision_resistant() {
    let first = name(&"A".repeat(400));
    assert!(first.starts_with("~scope-sha256-"));
    assert_ne!(first, name(&"A".repeat(401)));
    assert_ne!(name(&"a".repeat(400)), name(&"a".repeat(401)));
}

#[test]
fn test_digest_marker_is_outside_the_encoded_alphabet() {
    let name = name("customer-42/");
    assert!(!name.strip_prefix("~scope-").unwrap().contains('-'));
}

#[test]
fn test_derivation_is_deterministic() {
    let long = "a".repeat(400);
    for id in ["customer-42", "customer-42/", "caf\u{e9}", &long] {
        assert_eq!(name(id), name(id));
    }
}
