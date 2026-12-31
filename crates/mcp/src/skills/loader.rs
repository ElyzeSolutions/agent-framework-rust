//! Makes a skill from an archive of a server.

use agent_framework_core::Values;
use agent_framework_core::telemetry::{Telemetry, log_private};
use agent_framework_core::types::Result;
use agent_framework_skills::{
    FileSkill, InlineSkillResource, Skill as _, SkillFrontmatter, SkillMembers,
};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use tracing::{debug, warn};

use super::archive::{Files, is_zip, unpack};
use super::contents::{Blob, blob};
use super::index::Entry;
use super::read_if_there;
use super::reason::Reason;
use crate::McpServer;
use crate::result::label_of;

const SKILL_FILE: &str = "SKILL.md";

/// What an archive may have.
#[derive(Clone)]
pub(super) struct Limits {
    /// The endings of documents, in small letters.
    pub(super) extensions: Vec<String>,
    pub(super) depth: usize,
    pub(super) files: usize,
    pub(super) archive_bytes: usize,
    pub(super) unpacked_bytes: usize,
}

/// Loads the archive of an entry, with its security label. `None`: the entry is wrong, and the log says why.
///
/// A server that does not answer is an error, not a missing skill. Else a cache would lose the skill for a short failure.
pub(super) async fn load(
    server: &McpServer,
    limits: &Limits,
    entry: &Entry,
    values: &Values,
) -> Result<Option<(FileSkill, Option<Value>)>> {
    let (Some(name), Some(url)) = (&entry.name, &entry.url) else {
        debug!("Skipping an archive of an MCP server: it has no name or no address");
        return Ok(None);
    };
    let Some(result) = read_if_there(server, url, values).await? else {
        debug!("Skipping skill '{name}': the server does not have its archive");
        return Ok(None);
    };
    let Some(Ok(blob)) = blob(&result) else {
        warn!("Skipping skill '{name}': archive resource returned no binary content");
        return Ok(None);
    };
    let skill = build(limits, name, url, &blob, entry.digest.as_ref());
    if let Err(reason) = &skill {
        let reason = reason.log_text(Telemetry::of(values));
        // Safe in a log: `reason` has the words of the server only when the switch for private data is on.
        warn!("Skipping skill '{name}': {reason}");
    }
    Ok(skill.ok().map(|skill| (skill, label_of(&result))))
}

fn build(
    limits: &Limits,
    name: &str,
    url: &str,
    blob: &Blob,
    digest: Option<&Value>,
) -> Result<FileSkill, Reason> {
    let data = blob.bytes.as_slice();
    if data.is_empty() {
        return Err("archive resource returned empty content".into());
    }
    if data.len() > limits.archive_bytes {
        return Err(Reason::new(format!(
            "archive resource exceeds the maximum allowed size ({} bytes)",
            limits.archive_bytes
        )));
    }
    if let Some(digest) = digest {
        check_digest(digest, data)?;
    }
    let media_type = blob.media_type.as_deref();
    if !is_zip(data, media_type, url) {
        return Err(unknown_type(media_type.unwrap_or("(none)")));
    }
    let files = unpack(data, limits.files, limits.unpacked_bytes);
    let files = files.map_err(|reason| reason.in_step("Failed to extract archive"))?;
    skill_of(limits, name, url, &files)
}

/// A media type is a short word. The server can also write a sentence there, and that is private.
fn unknown_type(media_type: &str) -> Reason {
    let is_sign = |sign: char| sign.is_ascii_alphanumeric() || "/+-._()".contains(sign);
    let text = "unsupported archive media type";
    if media_type.len() <= 100 && media_type.chars().all(is_sign) {
        return Reason::new(format!("{text} '{media_type}'"));
    }
    Reason::new(text).with(media_type)
}

/// Compares the bytes with the digest of the list. It proves that both belong together, not that the server is honest.
fn check_digest(digest: &Value, data: &[u8]) -> Result<(), Reason> {
    let hex = digest
        .as_str()
        .and_then(|text| text.strip_prefix("sha256:"));
    let is_hex = |hex: &&str| {
        let mut bytes = hex.bytes();
        hex.len() == 64 && bytes.all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    };
    let Some(expected) = hex.filter(is_hex) else {
        return Err(
            "archive digest must be 'sha256:' followed by 64 lowercase hexadecimal characters"
                .into(),
        );
    };
    let digits = Sha256::digest(data);
    let digits: Vec<_> = digits.iter().map(|byte| format!("{byte:02x}")).collect();
    if digits.concat() != expected {
        return Err("archive digest does not match downloaded content".into());
    }
    Ok(())
}

fn skill_of(limits: &Limits, name: &str, url: &str, files: &Files) -> Result<FileSkill, Reason> {
    let (path, content) = skill_file(files)?;
    let document = std::str::from_utf8(content).map_err(|_| "SKILL.md is not valid UTF-8")?;
    let frontmatter = SkillFrontmatter::from_document(document, &format!("{name}/{SKILL_FILE}"));
    let frontmatter = frontmatter
        .map_err(|error| Reason::new("SKILL.md has no valid frontmatter").with(error.message()))?;
    if frontmatter.name() != name {
        let text = "SKILL.md frontmatter name does not match the advertised entry name";
        return Err(Reason::new(text).with(frontmatter.name()));
    }
    // The skill is the folder of the `SKILL.md`. What is outside of it does not belong to the skill.
    let folder = path.rfind('/').and_then(|end| path.get(..=end));
    let folder = folder.unwrap_or_default();
    let mut members = SkillMembers::new();
    for (key, content) in files {
        let Some(inside) = key.strip_prefix(folder).filter(|_| key != path) else {
            continue;
        };
        if !limits.has_document(inside) {
            continue;
        }
        let Ok(text) = std::str::from_utf8(content) else {
            debug!(
                "Skipping resource '{}' of skill '{name}': not valid UTF-8",
                log_private(inside)
            );
            continue;
        };
        let resource = InlineSkillResource::text(inside, text)
            .map_err(|error| Reason::new("a resource is not valid").with(error.message()))?;
        // Each path is there only one time, so a second file with the same name has other letters.
        members.add_resource(resource).map_err(|error| {
            Reason::new("resource names that differ only by case").with(error.message())
        })?;
    }
    let skill = FileSkill::new(frontmatter, document, url, members);
    debug!(
        "Loaded the archive of skill '{}'",
        skill.frontmatter().name()
    );
    Ok(skill)
}

/// The `SKILL.md` nearest to the root of the archive.
fn skill_file(files: &Files) -> Result<(&str, &[u8]), Reason> {
    let is_skill_file = |path: &str| {
        let name = path.rsplit('/').next().unwrap_or(path);
        name.eq_ignore_ascii_case(SKILL_FILE)
    };
    let found: Vec<_> = files
        .iter()
        .filter(|(path, _)| is_skill_file(path))
        .collect();
    let mut small: Vec<_> = found.iter().map(|(path, _)| path.to_lowercase()).collect();
    small.sort();
    small.dedup();
    if small.len() != found.len() {
        return Err("Archive contains SKILL.md paths that differ only by case.".into());
    }
    let nearest = found.into_iter().min_by_key(|(path, _)| {
        let depth = path.matches('/').count();
        (depth, path.as_str())
    });
    let (path, content) = nearest.ok_or("archive contains no SKILL.md")?;
    Ok((path, content))
}

impl Limits {
    /// True for a file that the model may read.
    fn has_document(&self, path: &str) -> bool {
        let name = path.rsplit('/').next().unwrap_or(path);
        let ending = name.rfind('.').filter(|start| *start > 0);
        let ending = ending
            .and_then(|start| name.get(start..))
            .unwrap_or_default();
        path.matches('/').count() < self.depth && self.extensions.contains(&ending.to_lowercase())
    }
}
