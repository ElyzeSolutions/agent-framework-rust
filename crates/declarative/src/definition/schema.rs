//! The shape of values: arguments of a tool, input and output of an agent.

use std::sync::Arc;

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{JsonSchemaFormat, ResponseFormat, canonical_schema};
use serde_json::Value as Json;

use super::reader::{Part, Source};
use super::{from_value, show_only};
use crate::value::{Record, Value};

/// One value of a schema.
#[derive(Clone, PartialEq, Default)]
pub struct Property {
    /// The name. An entry of a list has none.
    pub name: Option<String>,
    /// The type, for example `string`, `array` or `object`.
    pub kind: Option<String>,
    /// What the value is.
    pub description: Option<String>,
    /// The value must be there.
    pub required: bool,
    /// The value without another one.
    pub default: Option<Value>,
    /// One example.
    pub example: Option<Value>,
    /// The only values that fit. Empty: any value.
    pub allowed: Vec<Value>,
    /// The entries of an `array`.
    pub items: Option<Box<Property>>,
    /// The values of an `object`.
    pub properties: Vec<Property>,
}

/// The shape of a map of values.
#[derive(Clone, PartialEq, Default)]
pub struct PropertySchema {
    /// The name for the service.
    pub name: Option<String>,
    /// What the map is for.
    pub description: Option<String>,
    /// Examples of the whole map.
    pub examples: Vec<Record>,
    /// The service follows the schema exactly.
    pub strict: bool,
    /// The values.
    pub properties: Vec<Property>,
}

show_only!(Property: name kind);
show_only!(PropertySchema: strict properties);
from_value!(Property PropertySchema);

impl Part for Property {
    fn read(source: Source<'_>) -> Result<Self> {
        // `language: string` is the short form of `language: {type: string}`.
        if let Some(short) = source.short_form("type") {
            return short;
        }
        let fields = source.fields()?;
        let (kind, data_type) = (fields.text("kind")?, fields.text("type")?);
        let kind = kind.or(data_type);
        let is = |name| kind.as_deref() == Some(name);
        let property = Self {
            name: fields.name()?,
            description: fields.text("description")?,
            required: fields.boolean("required")?.unwrap_or_default(),
            default: fields.get("default").cloned(),
            example: fields.get("example").cloned(),
            allowed: fields.values("enum")?,
            items: if is("array") {
                fields.part("items")?.map(Box::new)
            } else {
                None
            },
            properties: if is("object") {
                read_properties(&fields)?
            } else {
                Vec::new()
            },
            kind,
        };
        fields.finish();
        Ok(property)
    }
}

impl Part for PropertySchema {
    fn read(source: Source<'_>) -> Result<Self> {
        // The arguments of a tool can be a plain list of properties.
        if let Some(short) = source.short_form("properties") {
            return short;
        }
        let fields = source.fields()?;
        let mut examples = Vec::new();
        for example in fields.values("examples")? {
            match example {
                Value::Record(example) => examples.push(example),
                _ => return Err(source.wrong("a map with a list of maps as `examples`")),
            }
        }
        let schema = Self {
            name: fields.text("schemaName")?,
            description: fields.text("schemaDescription")?,
            examples,
            strict: fields.boolean("strict")?.unwrap_or_default(),
            properties: read_properties(&fields)?,
        };
        for name in ["type", "kind", "name", "description"] {
            fields.get(name);
        }
        fields.finish();
        Ok(schema)
    }
}

fn read_properties(fields: &super::reader::Fields<'_>) -> Result<Vec<Property>> {
    let properties: Vec<Property> = fields.parts("properties")?;
    match properties.iter().position(|one| one.name.is_none()) {
        Some(index) => Err(super::reader::error(format!(
            "The property {index} of an object needs a name"
        ))),
        None => Ok(properties),
    }
}

impl PropertySchema {
    /// The JSON schema of the map.
    #[must_use]
    pub fn to_json_schema(&self) -> JsonMap {
        let mut schema = JsonMap::new();
        if !self.examples.is_empty() {
            let examples = self.examples.iter().map(|one| Json::Object(one.to_json()));
            schema.insert("examples".to_owned(), examples.collect());
        }
        schema.insert("type".to_owned(), "object".into());
        add_properties(&mut schema, &self.properties);
        schema
    }

    /// The form of an answer with this map. The service follows it exactly.
    pub(crate) fn to_response_format(&self) -> ResponseFormat {
        let mut schema = self.to_json_schema();
        schema.insert("additionalProperties".to_owned(), false.into());
        ResponseFormat::JsonSchema(JsonSchemaFormat {
            name: self.name.clone().unwrap_or_else(|| "response".to_owned()),
            schema: Arc::new(canonical_schema(Json::Object(schema))),
            strict: true,
            description: self.description.clone(),
        })
    }
}

impl Property {
    fn to_json_schema(&self) -> Json {
        let mut schema = JsonMap::new();
        if let Some(kind) = &self.kind {
            let (kind, format) = json_type(kind);
            schema.insert("type".to_owned(), kind.into());
            if let Some(format) = format {
                schema.insert("format".to_owned(), format.into());
            }
        }
        if let Some(description) = &self.description {
            schema.insert("description".to_owned(), description.as_str().into());
        }
        for (name, value) in [("default", &self.default), ("example", &self.example)] {
            if let Some(value) = value {
                schema.insert(name.to_owned(), value.to_json());
            }
        }
        if !self.allowed.is_empty() {
            let allowed = self.allowed.iter().map(Value::to_json).collect();
            schema.insert("enum".to_owned(), allowed);
        }
        if let Some(items) = &self.items {
            schema.insert("items".to_owned(), items.to_json_schema());
        }
        if self.kind.as_deref() == Some("object") {
            add_properties(&mut schema, &self.properties);
            // A service that follows a schema exactly wants closed objects at each depth.
            schema.insert("additionalProperties".to_owned(), false.into());
        }
        Json::Object(schema)
    }
}

/// The type of JSON schema for a type of a definition, and its format.
fn json_type(kind: &str) -> (&str, Option<&'static str>) {
    match kind {
        "datetime" | "dateTime" => ("string", Some("date-time")),
        "date" => ("string", Some("date")),
        "time" => ("string", Some("time")),
        "guid" => ("string", None),
        other => (other, None),
    }
}

fn add_properties(schema: &mut JsonMap, properties: &[Property]) {
    let mut entries = JsonMap::new();
    let mut required = Vec::new();
    for property in properties {
        let name = property.name.clone().unwrap_or_default();
        if property.required {
            required.push(Json::from(name.as_str()));
        }
        entries.insert(name, property.to_json_schema());
    }
    schema.insert("properties".to_owned(), Json::Object(entries));
    if !required.is_empty() {
        schema.insert("required".to_owned(), Json::Array(required));
    }
}
