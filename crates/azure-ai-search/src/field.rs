//! What a field of a definition means for the service.

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::NumberRange;
use agent_framework_vectors::{
    Element, Field, FieldType, IndexKind, Metric, VectorField, read_options,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::STORE;

/// The name of the option of a field that holds the options of this crate.
const OPTIONS: &str = "azure_ai_search";

pub(crate) const TEXT: &str = "Edm.String";
pub(crate) const BOOL: &str = "Edm.Boolean";
pub(crate) const DATE_TIME: &str = "Edm.DateTimeOffset";
pub(crate) const TEXTS: &str = "Collection(Edm.String)";
pub(crate) const NUMBERS: [&str; 3] = ["Edm.Int64", "Edm.Int32", "Edm.Double"];

const DATA_TYPES: [&str; 10] = [
    TEXT,
    BOOL,
    "Edm.Int64",
    "Edm.Int32",
    "Edm.Double",
    DATE_TIME,
    TEXTS,
    "Collection(Edm.Boolean)",
    "Collection(Edm.Int64)",
    "Collection(Edm.Double)",
];

/// The kinds of number that a vector of the service can have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Number {
    Single,
    Half,
    Int16,
    SByte,
}

impl Number {
    fn of(edm: &str) -> Option<Self> {
        Some(match edm {
            "Collection(Edm.Single)" => Self::Single,
            "Collection(Edm.Half)" => Self::Half,
            "Collection(Edm.Int16)" => Self::Int16,
            "Collection(Edm.SByte)" => Self::SByte,
            _ => return None,
        })
    }

    /// The values that it can have.
    pub(crate) fn range(self) -> NumberRange {
        match self {
            Self::Single => NumberRange::FLOAT32,
            Self::Half => NumberRange {
                smallest: -65504.0,
                biggest: 65504.0,
                is_whole: false,
            },
            Self::Int16 => NumberRange::whole(f64::from(i16::MIN), f64::from(i16::MAX)),
            Self::SByte => NumberRange::INT8,
        }
    }
}

/// The options of a field. `null` is the same as no option.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldOptions {
    #[serde(rename = "type")]
    ty: Option<String>,
    sortable: Option<bool>,
    facetable: Option<bool>,
    analyzer_name: Option<String>,
    search_analyzer_name: Option<String>,
    index_analyzer_name: Option<String>,
    synonym_map_names: Option<Vec<String>>,
    vector_search_profile_name: Option<String>,
    stored: Option<bool>,
    retrievable: Option<bool>,
    permission_filter: Option<Value>,
    sensitivity_label_id: Option<bool>,
    sensitivity_label_name: Option<bool>,
    source_document_id: Option<bool>,
    sharepoint_site_url: Option<bool>,
}

impl FieldOptions {
    fn read(field: &Field) -> Result<Self> {
        let options = field.provider_options();
        if let Some(name) = options.keys().find(|name| *name != OPTIONS) {
            return unsupported(format!(
                "Unsupported {STORE} field option '{name}'; put the options into '{OPTIONS}'."
            ));
        }
        match options.get(OPTIONS) {
            None | Some(Value::Null) => Ok(Self::default()),
            Some(Value::Object(options)) => read_options(options),
            Some(_) => wrong(format!("The field option '{OPTIONS}' must be an object.")),
        }
    }

    fn needs_preview(&self) -> bool {
        self.permission_filter.is_some()
            || self.sensitivity_label_id.is_some()
            || self.sensitivity_label_name.is_some()
            || self.source_document_id.is_some()
            || self.sharepoint_site_url.is_some()
    }

    /// The options that are there, with their names in the service.
    fn into_json(self) -> JsonMap {
        let options = [
            ("sortable", self.sortable.map(Value::from)),
            ("facetable", self.facetable.map(Value::from)),
            ("analyzer", self.analyzer_name.map(Value::from)),
            ("searchAnalyzer", self.search_analyzer_name.map(Value::from)),
            ("indexAnalyzer", self.index_analyzer_name.map(Value::from)),
            ("synonymMaps", self.synonym_map_names.map(Value::from)),
            (
                "vectorSearchProfile",
                self.vector_search_profile_name.map(Value::from),
            ),
            ("stored", self.stored.map(Value::from)),
            ("retrievable", self.retrievable.map(Value::from)),
            ("permissionFilter", self.permission_filter),
            (
                "sensitivityLabelId",
                self.sensitivity_label_id.map(Value::from),
            ),
            (
                "sensitivityLabelName",
                self.sensitivity_label_name.map(Value::from),
            ),
            ("sourceDocumentId", self.source_document_id.map(Value::from)),
            (
                "sharepointSiteUrl",
                self.sharepoint_site_url.map(Value::from),
            ),
        ];
        let options = options.into_iter();
        options
            .filter_map(|(name, value)| Some((name.to_owned(), value?)))
            .collect()
    }
}

/// A field as the index has it.
#[derive(Debug)]
pub(crate) struct IndexField {
    /// The name in the index.
    pub(crate) name: String,
    /// The type in the index.
    pub(crate) edm: String,
    /// The numbers, when it is a vector.
    pub(crate) number: Option<Number>,
    pub(crate) is_sortable: bool,
    pub(crate) is_retrievable: bool,
    pub(crate) needs_preview: bool,
    /// The profile of a vector.
    pub(crate) profile: Option<String>,
    /// The definition for the service.
    pub(crate) json: Value,
}

fn wrong<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::InvalidValue, text))
}

fn unsupported<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::Unsupported, text))
}

/// A name that can stand in a filter as it is.
fn check_name(name: &str) -> Result<()> {
    let mut letters = name.bytes();
    if letters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && letters.all(|letter| letter.is_ascii_alphanumeric() || letter == b'_')
    {
        return Ok(());
    }
    wrong("Azure AI Search field storage names must be simple ASCII identifiers.")
}

fn scalar(ty: &FieldType) -> Option<&'static str> {
    Some(match ty {
        // A field without a type is a text, as in the other versions of this store.
        FieldType::Text | FieldType::Json => TEXT,
        FieldType::Bool => BOOL,
        FieldType::Integer => "Edm.Int64",
        FieldType::Float => "Edm.Double",
        _ => return None,
    })
}

fn data_type(ty: &FieldType) -> Result<String> {
    let edm = match ty {
        FieldType::DateTime => Some(DATE_TIME.to_owned()),
        FieldType::List(item) => scalar(item).map(|item| format!("Collection({item})")),
        ty => scalar(ty).map(str::to_owned),
    };
    edm.map_or_else(
        || {
            unsupported(format!(
                "Azure AI Search has no type for a field of the type '{ty}'; name one with the option 'type'."
            ))
        },
        Ok,
    )
}

fn vector_type(element: &Element) -> &'static str {
    match element {
        Element::Float16 => "Collection(Edm.Half)",
        Element::Int16 => "Collection(Edm.Int16)",
        Element::Int8 => "Collection(Edm.SByte)",
        // The capabilities refuse every other one.
        _ => "Collection(Edm.Single)",
    }
}

/// The name of a metric in the service.
pub(crate) fn metric(metric: &Metric) -> Result<&'static str> {
    Ok(match metric {
        Metric::Default | Metric::CosineSimilarity | Metric::CosineDistance => "cosine",
        Metric::DotProduct => "dotProduct",
        Metric::EuclideanDistance => "euclidean",
        other => return unsupported(format!("Unsupported Azure AI Search metric '{other}'.")),
    })
}

impl IndexField {
    pub(crate) fn of(field: &Field) -> Result<Self> {
        let name = field.storage_name();
        check_name(name)?;
        let options = FieldOptions::read(field)?;
        if let Some(vector) = field.as_vector() {
            return Self::vector(field, vector, options);
        }
        let ty = field.ty().unwrap_or(&FieldType::Json);
        let edm = match options.ty.clone() {
            Some(edm) => edm,
            None => data_type(ty)?,
        };
        if field.is_key() && edm != TEXT {
            return wrong("Azure AI Search keys must use Edm.String.");
        }
        if options.retrievable == Some(false) {
            return wrong("Key and data fields must be retrievable to reconstruct records.");
        }
        if !DATA_TYPES.contains(&edm.as_str()) {
            return unsupported(format!(
                "Unsupported Azure AI Search data field type '{edm}'."
            ));
        }
        let mut json = JsonMap::from_iter([
            ("name".to_owned(), json!(name)),
            ("type".to_owned(), json!(edm)),
            ("key".to_owned(), json!(field.is_key())),
            ("searchable".to_owned(), json!(field.is_full_text_indexed())),
            (
                "filterable".to_owned(),
                json!(field.is_key() || field.is_indexed()),
            ),
        ]);
        let (is_sortable, needs_preview) =
            (options.sortable == Some(true), options.needs_preview());
        json.extend(options.into_json());
        Ok(Self {
            name: name.to_owned(),
            edm,
            number: None,
            is_sortable,
            is_retrievable: true,
            needs_preview,
            profile: None,
            json: json.into(),
        })
    }

    fn vector(field: &Field, vector: &VectorField, mut options: FieldOptions) -> Result<Self> {
        let name = field.storage_name();
        let edm = options.ty.take();
        let edm = edm.unwrap_or_else(|| vector_type(&vector.element).to_owned());
        let Some(number) = Number::of(&edm) else {
            return unsupported(
                "Azure AI Search vector fields require a supported dense numeric collection.",
            );
        };
        if options.sortable == Some(true)
            || options.facetable == Some(true)
            || options
                .synonym_map_names
                .as_ref()
                .is_some_and(|names| !names.is_empty())
            || options.analyzer_name.is_some()
            || options.search_analyzer_name.is_some()
            || options.index_analyzer_name.is_some()
        {
            return wrong(
                "Azure AI Search vector fields cannot be filterable, sortable, facetable, or analyzed.",
            );
        }
        let is_stored = options.stored != Some(false);
        let is_retrievable = options.retrievable.unwrap_or(is_stored);
        if !is_stored && is_retrievable {
            return wrong(
                "Azure AI Search vector fields with stored=False require retrievable=False.",
            );
        }
        if !matches!(
            vector.index,
            IndexKind::Default | IndexKind::Hnsw | IndexKind::Flat
        ) {
            return unsupported(format!(
                "Unsupported Azure AI Search vector index kind '{}'.",
                vector.index
            ));
        }
        metric(&vector.metric)?;
        options.retrievable = Some(is_retrievable);
        let profile = options
            .vector_search_profile_name
            .get_or_insert_with(|| format!("{name}_profile"))
            .clone();
        let needs_preview = options.needs_preview();
        let mut json = JsonMap::from_iter([
            ("name".to_owned(), json!(name)),
            ("type".to_owned(), json!(edm)),
            ("key".to_owned(), json!(false)),
            ("searchable".to_owned(), json!(true)),
            ("filterable".to_owned(), json!(false)),
            ("dimensions".to_owned(), json!(vector.dimensions)),
        ]);
        json.extend(options.into_json());
        Ok(Self {
            name: name.to_owned(),
            edm,
            number: Some(number),
            is_sortable: false,
            is_retrievable,
            needs_preview,
            profile: Some(profile),
            json: json.into(),
        })
    }
}
