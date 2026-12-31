//! A server with skills, and ZIP files.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::sync::Arc;

use agent_framework_core::types::Content;
use agent_framework_core::{ContextProvider as _, Tool, ToolContext, Turn, Values};
use agent_framework_mcp::{McpError, McpServer, McpSkill, McpSkillsSource};
use agent_framework_skills::{
    Skill, SkillFrontmatter, SkillsProvider, SkillsSource, SkillsSourceContext,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::support::fake::FakeServer;

pub const SKILL_MD: &str = "---\nname: unit-converter\ndescription: Convert between common units.\n---\n\
                            # Unit Converter\n\nBody content here.\n";
pub const ARCHIVE_SKILL_MD: &str = "---\nname: packaged-skill\ndescription: A skill delivered as an archive.\n---\n\
                                    # Packaged Skill\n\nInstructions from an archive.\n";

pub const INDEX: &str = "skill://index.json";
pub const SKILL: &str = "skill://unit-converter/SKILL.md";
pub const ARCHIVE: &str = "skill://archives/packaged-skill.zip";
pub const ZIP: &str = "application/zip";

/// How a server says that it does not have a resource.
pub type Missing = fn(&str) -> McpError;

pub fn legacy_missing(uri: &str) -> McpError {
    McpError::rpc(-32002, format!("Resource not found: {uri}"))
}

pub fn modern_missing(uri: &str) -> McpError {
    McpError::Rpc {
        code: -32602,
        message: "Resource not found".into(),
        data: Some(json!({"uri": uri})),
    }
}

pub const BOTH_MISSING: [Missing; 2] = [legacy_missing, modern_missing];

pub fn text(text: &str) -> Value {
    json!({"contents": [{"uri": "skill://test", "text": text, "mimeType": "text/markdown"}]})
}

pub fn blob(data: &[u8], media_type: &str) -> Value {
    let blob = STANDARD.encode(data);
    json!({"contents": [{"uri": "skill://test", "blob": blob, "mimeType": media_type}]})
}

/// The list with these skills.
pub fn index(skills: Value) -> Value {
    let schema = "https://schemas.agentskills.io/discovery/0.2.0/schema.json";
    text(&json!({"$schema": schema, "skills": skills}).to_string())
}

pub fn skill_entry() -> Value {
    json!({
        "name": "unit-converter",
        "type": "skill-md",
        "description": "Convert between common units.",
        "url": SKILL,
    })
}

pub fn archive_entry() -> Value {
    json!({
        "name": "packaged-skill",
        "type": "archive",
        "description": "A skill delivered as an archive.",
        "url": ARCHIVE,
    })
}

/// A server with these resources.
pub fn server<const N: usize>(resources: [(&str, Value); N]) -> FakeServer {
    server_without(legacy_missing, resources)
}

/// The same with another answer for a resource that is not there.
pub fn server_without<const N: usize>(
    missing: Missing,
    resources: [(&str, Value); N],
) -> FakeServer {
    let resources = resources.map(|(uri, result)| (uri.to_owned(), result));
    let resources = BTreeMap::from(resources);
    FakeServer::new().on("resources/read", move |params| {
        let uri = params["uri"].as_str().unwrap();
        resources.get(uri).cloned().ok_or_else(|| missing(uri))
    })
}

/// A server that fails for each resource.
pub fn failing(error: McpError) -> FakeServer {
    FakeServer::new().on("resources/read", move |_| Err(error.clone()))
}

/// A server with one archive.
pub fn archive_server(archive: &[u8]) -> FakeServer {
    archive_server_with(&archive_entry(), archive, ZIP)
}

pub fn archive_server_with(entry: &Value, archive: &[u8], media_type: &str) -> FakeServer {
    let url = entry["url"].as_str().unwrap();
    server([
        (INDEX, index(json!([entry]))),
        (url, blob(archive, media_type)),
    ])
}

/// The addresses that the server was asked for.
pub fn reads(server: &FakeServer) -> Vec<String> {
    let seen = server.seen("resources/read").into_iter();
    seen.map(|seen| seen.params["uri"].as_str().unwrap().to_owned())
        .collect()
}

pub fn source(server: &FakeServer) -> McpSkillsSource {
    McpSkillsSource::new(server.server())
}

pub type Skills = Vec<Arc<dyn Skill>>;

pub async fn skills_of(source: &impl SkillsSource) -> Skills {
    let context = SkillsSourceContext::default();
    source.skills(&context).await.unwrap()
}

pub async fn skills(server: &FakeServer) -> Skills {
    skills_of(&source(server)).await
}

/// The only skill of a server.
pub async fn one(server: &FakeServer) -> Arc<dyn Skill> {
    let mut skills = skills(server).await;
    assert_eq!(skills.len(), 1);
    skills.remove(0)
}

/// Why the source failed.
pub async fn failure(server: &FakeServer) -> McpError {
    let context = SkillsSourceContext::default();
    let Err(error) = source(server).skills(&context).await else {
        panic!("the source must fail");
    };
    error.downcast_ref::<McpError>().unwrap().clone()
}

pub fn names(skills: &Skills) -> Vec<&str> {
    let names = skills.iter().map(|skill| skill.frontmatter().name());
    names.collect()
}

/// The skill of most tests, without a list.
pub fn skill(server: McpServer) -> McpSkill {
    skill_at(server, SKILL)
}

pub fn skill_at(server: McpServer, address: &str) -> McpSkill {
    let frontmatter = SkillFrontmatter::new("unit-converter", "Convert between common units.");
    McpSkill::new(server, frontmatter.unwrap(), address, Values::new())
}

/// Reads a document of a skill. `None`: the skill does not have it.
pub async fn read(skill: &dyn Skill, name: &str) -> Option<Vec<Content>> {
    let resource = skill.resource(name).await.unwrap()?;
    Some(resource.read(ToolContext::default()).await.unwrap())
}

pub async fn read_text(skill: &dyn Skill, name: &str) -> Option<String> {
    Some(crate::support::text(&read(skill, name).await?))
}

/// The tools of a run with these skills.
pub async fn tools(source: impl SkillsSource + 'static) -> Vec<Tool> {
    let mut turn = Turn::default();
    let provider = SkillsProvider::from_source(source);
    provider.before_run(&mut turn).await.unwrap();
    turn.tools
}

pub fn sha256(data: &[u8]) -> String {
    let digits = Sha256::digest(data);
    let digits: Vec<_> = digits.iter().map(|byte| format!("{byte:02x}")).collect();
    digits.concat()
}

/// A ZIP file. A usual writer refuses names that are there two times, so this one writes the bytes itself.
pub fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut archive, mut directory) = (Vec::new(), Vec::new());
    for (name, content) in files {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(content).unwrap();
        let packed = encoder.finish().unwrap();
        let mut crc = Crc::new();
        crc.update(content);
        // The version, names in UTF-8, DEFLATE, and 1 January 1980.
        let mut facts = Vec::new();
        for short in [20_u16, 0x800, 8, 0, 0x21] {
            facts.extend(short.to_le_bytes());
        }
        facts.extend(crc.sum().to_le_bytes());
        facts.extend(size(packed.len()).to_le_bytes());
        facts.extend(size(content.len()).to_le_bytes());
        facts.extend(size(name.len()).to_le_bytes()[..2].iter());
        facts.extend([0, 0]);
        let start = size(archive.len());
        archive.extend(b"PK\x03\x04");
        archive.extend(&facts);
        archive.extend(name.as_bytes());
        archive.extend(packed);
        directory.extend(b"PK\x01\x02\x14\x00");
        directory.extend(facts);
        directory.extend([0; 10]);
        directory.extend(start.to_le_bytes());
        directory.extend(name.as_bytes());
    }
    let start = size(archive.len());
    let count = &size(files.len()).to_le_bytes()[..2];
    archive.extend(&directory);
    archive.extend(b"PK\x05\x06\x00\x00\x00\x00");
    archive.extend(count);
    archive.extend(count);
    archive.extend(size(directory.len()).to_le_bytes());
    archive.extend(start.to_le_bytes());
    archive.extend([0, 0]);
    archive
}

fn size(size: usize) -> u32 {
    u32::try_from(size).unwrap()
}

/// An archive with only a `SKILL.md`.
pub fn zip_of(document: &str) -> Vec<u8> {
    zip(&[("SKILL.md", document.as_bytes())])
}

/// `A`, percent-encoded this many times. Two times it is `%2541`.
pub fn encode(times: usize) -> String {
    format!("%{}41", "25".repeat(times - 1))
}
