//! The answers to `skills/list`, `skills/get` and `resources/read`, and what they say about their age and about who may see them.

use std::collections::BTreeMap;
use std::time::Duration;

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_skills::SkillFrontmatter;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::{Number, Value};

use super::wrong;
use crate::result::size_within;

/// How long an answer is fresh, and who may see it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Terms {
    /// Nothing: the server did not say it. A negative time is zero.
    #[serde(default, deserialize_with = "ttl")]
    pub(super) ttl_ms: Option<Duration>,
    #[serde(default, deserialize_with = "scope")]
    pub(super) cache_scope: Option<Scope>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    /// All callers get the same answer.
    Public,
    /// The answer depends on the person who asks.
    Private,
}

fn ttl<'de, D: Deserializer<'de>>(json: D) -> std::result::Result<Option<Duration>, D::Error> {
    let millis = Option::<Number>::deserialize(json)?;
    Ok(millis.map(|millis| {
        if let Some(millis) = millis.as_u64() {
            return Duration::from_millis(millis);
        }
        let seconds = millis.as_f64().unwrap_or_default().max(0.0) / 1000.0;
        Duration::try_from_secs_f64(seconds).unwrap_or(Duration::MAX)
    }))
}

fn scope<'de, D: Deserializer<'de>>(json: D) -> std::result::Result<Option<Scope>, D::Error> {
    let scope = Option::<String>::deserialize(json)?;
    let scope = scope.map(|scope| match scope.to_ascii_lowercase().as_str() {
        "public" => Ok(Scope::Public),
        "private" => Ok(Scope::Private),
        _ => Err(serde::de::Error::custom(
            "the cacheScope must be 'public' or 'private'",
        )),
    });
    scope.transpose()
}

/// One page of the list.
pub(super) struct Page {
    pub(super) skills: Vec<Value>,
    pub(super) next: Option<String>,
    pub(super) terms: Terms,
}

impl Page {
    pub(super) fn read(answer: JsonMap) -> Result<Self> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Fields {
            result_type: String,
            skills: Vec<Value>,
            next_cursor: Option<String>,
            #[serde(flatten)]
            terms: Terms,
        }
        let fields: Fields = parse("skills/list", Value::Object(answer))?;
        check_type("skills/list", &fields.result_type)?;
        Ok(Self {
            skills: fields.skills,
            next: fields.next_cursor,
            terms: fields.terms,
        })
    }
}

/// The answer to `skills/get`.
pub(super) fn one_skill(answer: JsonMap) -> Result<(Listed, Terms)> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Fields {
        result_type: String,
        skill: Value,
        #[serde(flatten)]
        terms: Terms,
    }
    let fields: Fields = parse("skills/get", Value::Object(answer))?;
    check_type("skills/get", &fields.result_type)?;
    Ok((Listed::read("skills/get", fields.skill)?, fields.terms))
}

pub(super) fn terms(method: &str, answer: &JsonMap) -> Result<Terms> {
    let fields = ["ttlMs", "cacheScope"].into_iter().filter_map(|key| {
        let value = answer.get(key)?;
        Some((key.to_owned(), value.clone()))
    });
    parse(method, Value::Object(fields.collect()))
}

fn check_type(method: &str, kind: &str) -> Result<()> {
    if kind == "complete" {
        return Ok(());
    }
    Err(wrong(format!(
        "A {method} result must have resultType 'complete'. Received resultType '{kind}'."
    )))
}

fn parse<T: DeserializeOwned>(method: &str, json: Value) -> Result<T> {
    serde_json::from_value(json).map_err(|error| {
        wrong(format!(
            "The {method} result of the server is wrong: {error}."
        ))
    })
}

/// One skill as the server lists it. Its rules are not checked yet.
pub(super) struct Listed {
    pub(super) uri: String,
    /// The bytes of its JSON.
    pub(super) bytes: usize,
    /// All metadata, also what this version does not know.
    pub(super) metadata: JsonMap,
    known: Known,
    /// Nothing: the server has no list of the files.
    pub(super) files: Option<Vec<File>>,
}

/// One file of a skill.
#[derive(Deserialize)]
pub(super) struct File {
    pub(super) uri: String,
    pub(super) digest: String,
    pub(super) size: i64,
}

#[derive(Deserialize)]
struct Known {
    name: String,
    description: String,
    license: Option<String>,
    compatibility: Option<String>,
    metadata: Option<JsonMap>,
}

impl Listed {
    pub(super) fn read(method: &str, json: Value) -> Result<Self> {
        #[derive(Deserialize)]
        struct Fields {
            uri: String,
            frontmatter: JsonMap,
            resources: Value,
        }
        if json.is_null() {
            return Err(wrong(format!(
                "The {method} result contains a null skill entry."
            )));
        }
        let bytes = size_within(&json, usize::MAX).unwrap_or(usize::MAX);
        let fields: Fields = parse(method, json)?;
        let files = match fields.resources {
            Value::String(kind) if kind == "dynamic" => None,
            Value::Array(files) => {
                let files = files.into_iter().map(|file| parse(method, file));
                Some(files.collect::<Result<_>>()?)
            }
            _ => {
                return Err(wrong(format!(
                    "The {method} result of the server is wrong: the resources of a skill must be a list or \"dynamic\"."
                )));
            }
        };
        Ok(Self {
            uri: fields.uri,
            bytes,
            known: parse(method, Value::Object(fields.frontmatter.clone()))?,
            metadata: fields.frontmatter,
            files,
        })
    }

    /// What the program and the model see before the skill is loaded.
    pub(super) fn frontmatter(&self) -> Result<SkillFrontmatter> {
        let known = &self.known;
        let checked = SkillFrontmatter::new(&known.name, &known.description);
        let checked = checked.and_then(|mut frontmatter| {
            // It is only checked: the server says it again in the file.
            frontmatter.set_compatibility(known.compatibility.clone())?;
            frontmatter.set_compatibility(None)?;
            Ok(frontmatter)
        });
        let mut frontmatter = checked.map_err(|error| {
            let (uri, reason) = (&self.uri, error.message());
            wrong(format!("Skill '{uri}' has invalid frontmatter: {reason}"))
        })?;
        frontmatter.license.clone_from(&known.license);
        frontmatter.metadata = known.metadata.as_ref().map(texts);
        Ok(frontmatter)
    }
}

/// A value that is no text is written as JSON.
fn texts(metadata: &JsonMap) -> BTreeMap<String, String> {
    let texts = metadata.iter().map(|(key, value)| {
        let text = value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned);
        (key.clone(), text)
    });
    texts.collect()
}
