//! What a skill of the list must look like before anything of it is used.

use std::collections::HashMap;

use agent_framework_core::types::Result;
use sha2::{Digest as _, Sha256};

use super::answer::{File, Listed};
use super::document::{Document, too_large};
use super::{Limits, wrong};
use crate::skills::name;

const SKILL_FILE: &str = "SKILL.md";

/// The size and the digest that a file must have.
pub(super) struct Expected {
    digest: String,
    size: usize,
}

impl Expected {
    /// What is different in this document.
    pub(super) fn difference(&self, document: &Document) -> Option<&'static str> {
        let bytes = document.as_bytes();
        if bytes.len() != self.size {
            return Some("byte size");
        }
        let digits = Sha256::digest(bytes);
        let digits: Vec<_> = digits.iter().map(|byte| format!("{byte:02x}")).collect();
        (digits.concat() != self.digest).then_some("SHA-256 digest")
    }
}

/// Checks the address, and gives the address of the folder with `/` at its end.
pub(super) fn root(skill: &Listed, name: &str) -> Result<String> {
    let uri = &skill.uri;
    let folder = uri.strip_suffix("/SKILL.md").filter(|_| is_absolute(uri));
    let Some(folder) = folder else {
        return Err(wrong(
            "A skill entry must specify an absolute SKILL.md resource URI.",
        ));
    };
    // `custom:unit-converter/SKILL.md` has no slash before the name.
    let last = match folder.rsplit_once('/') {
        Some((_, last)) => last,
        None => folder.split_once(':').map_or(folder, |(_, last)| last),
    };
    if last != name {
        return Err(wrong(format!(
            "Skill URI '{uri}' must end with its frontmatter name followed by /{SKILL_FILE}."
        )));
    }
    Ok(format!("{folder}/"))
}

fn is_absolute(uri: &str) -> bool {
    let is_scheme = |scheme: &str| {
        let is_known =
            |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.');
        scheme.starts_with(|first: char| first.is_ascii_alphabetic())
            && scheme.bytes().all(is_known)
    };
    let has_scheme = uri
        .split_once(':')
        .is_some_and(|(scheme, _)| is_scheme(scheme));
    has_scheme && !uri.contains('\\') && !uri.chars().any(char::is_control)
}

/// Checks the list of the files of a skill.
pub(super) fn files(
    skill: &str,
    root: &str,
    files: Vec<File>,
    limits: &Limits,
) -> Result<HashMap<String, Expected>> {
    if files.len() > limits.resources {
        let (count, limit) = (files.len(), limits.resources);
        return Err(wrong(format!(
            "Skill '{skill}' lists {count} resources, exceeding the maximum of {limit}."
        )));
    }
    let mut known = HashMap::with_capacity(files.len());
    let mut left = limits.bytes;
    for file in files {
        let expected = expected(skill, root, &file, limits)?;
        let Some(rest) = left.checked_sub(expected.size) else {
            let limit = limits.bytes;
            return Err(wrong(format!(
                "Skill '{skill}' lists resources exceeding the maximum combined size ({limit} bytes)."
            )));
        };
        left = rest;
        if known.contains_key(&file.uri) {
            let uri = file.uri;
            return Err(wrong(format!(
                "Skill '{skill}' contains a duplicate resource URI '{uri}'."
            )));
        }
        known.insert(file.uri, expected);
    }
    if !known.contains_key(skill) {
        return Err(wrong(format!(
            "Skill '{skill}' must include {SKILL_FILE} in its resource manifest."
        )));
    }
    Ok(known)
}

fn expected(skill: &str, root: &str, file: &File, limits: &Limits) -> Result<Expected> {
    let uri = &file.uri;
    let is_inside = uri
        .strip_prefix(root)
        .is_some_and(|inside| !inside.is_empty() && name::is_inside(inside));
    if !is_inside {
        return Err(wrong(format!(
            "Skill '{skill}' contains an invalid resource manifest entry."
        )));
    }
    let digest = file.digest.strip_prefix("sha256:");
    let is_hex = |hex: &&str| {
        let mut bytes = hex.bytes();
        hex.len() == 64 && bytes.all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    };
    let Some(digest) = digest.filter(is_hex) else {
        return Err(wrong(format!(
            "Resource '{uri}' must specify a digest as 'sha256:' followed by 64 lowercase hexadecimal characters."
        )));
    };
    if file.size < 0 {
        return Err(wrong(format!(
            "Resource '{uri}' must specify a nonnegative size in bytes."
        )));
    }
    let size = usize::try_from(file.size).unwrap_or(usize::MAX);
    if size > limits.bytes {
        return Err(too_large(uri, limits.bytes));
    }
    Ok(Expected {
        digest: digest.to_owned(),
        size,
    })
}

/// True for a name that means the `SKILL.md` itself, also when it is written as `./SKILL.md` or `%53KILL.md`.
pub(super) fn is_skill_file(name: &str) -> bool {
    let path = name.split(['?', '#']).next().unwrap_or(name);
    let Some(path) = name::decode_all(path) else {
        return false;
    };
    let mut parts = path.split('/').filter(|part| !matches!(*part, "" | "."));
    parts.next() == Some(SKILL_FILE) && parts.next().is_none()
}
