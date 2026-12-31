//! Small parts: the template of instructions, versions and variables.

use agent_framework_core::Secret;
use agent_framework_core::types::Result;

use super::reader::{Part, Source};
use super::{from_value, show_only};
use crate::value::Record;

/// The language of a template.
#[derive(Clone, PartialEq, Default)]
pub struct Format {
    /// The name of the language.
    pub kind: Option<String>,
    /// A value that is not there is an error.
    pub strict: bool,
    /// Options of the language.
    pub options: Record,
}

/// What reads the text that a template gives.
#[derive(Clone, PartialEq, Default)]
pub struct Parser {
    /// The name of the parser.
    pub kind: Option<String>,
    /// Options of the parser.
    pub options: Record,
}

/// How the instructions become a text.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Template {
    /// The language.
    pub format: Option<Format>,
    /// What reads the text.
    pub parser: Option<Parser>,
}

/// The version of a protocol that an agent speaks.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ProtocolVersion {
    /// The name of the protocol.
    pub protocol: Option<String>,
    /// Its version.
    pub version: Option<String>,
}

/// A variable that an agent needs.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct EnvironmentVariable {
    /// The name.
    pub name: Option<String>,
    /// The value.
    pub value: Option<Secret>,
}

show_only!(Format: kind strict);
show_only!(Parser: kind);
from_value!(Format Parser Template ProtocolVersion EnvironmentVariable);

impl Part for Format {
    fn read(source: Source<'_>) -> Result<Self> {
        if let Some(short) = source.short_form("kind") {
            return short;
        }
        let fields = source.fields()?;
        let format = Self {
            kind: fields.text("kind")?,
            strict: fields.boolean("strict")?.unwrap_or_default(),
            options: fields.record("options")?.unwrap_or_default(),
        };
        fields.finish();
        Ok(format)
    }
}

impl Part for Parser {
    fn read(source: Source<'_>) -> Result<Self> {
        if let Some(short) = source.short_form("kind") {
            return short;
        }
        let fields = source.fields()?;
        let parser = Self {
            kind: fields.text("kind")?,
            options: fields.record("options")?.unwrap_or_default(),
        };
        fields.finish();
        Ok(parser)
    }
}

impl Part for Template {
    fn read(source: Source<'_>) -> Result<Self> {
        let fields = source.fields()?;
        let template = Self {
            format: fields.part("format")?,
            parser: fields.part("parser")?,
        };
        fields.get("kind");
        fields.finish();
        Ok(template)
    }
}

impl Part for ProtocolVersion {
    fn read(source: Source<'_>) -> Result<Self> {
        let fields = source.fields()?;
        let version = Self {
            protocol: fields.text("protocol")?,
            version: fields.text("version")?,
        };
        fields.get("kind");
        fields.finish();
        Ok(version)
    }
}

impl Part for EnvironmentVariable {
    fn read(source: Source<'_>) -> Result<Self> {
        let fields = source.fields()?;
        let variable = Self {
            name: fields.name()?,
            value: fields.text("value")?.map(Secret::from),
        };
        fields.get("kind");
        fields.finish();
        Ok(variable)
    }
}
