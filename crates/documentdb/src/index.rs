//! The indexes of a collection.

use agent_framework_mongodb::driver::{MongoError, read_all};
use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::{IndexKind, Metric, VectorField, read_options};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::mongodb::Database;
use crate::mongodb::bson::{Bson, Document, doc};
use crate::{STORE, limited, unsupported, wrong};

/// Another program made the same index in the same moment.
const RACES: [i32; 3] = [68, 85, 86];

/// The options of a vector field. `null` is the same as no option.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldOptions {
    num_lists: Option<i64>,
    m: Option<i64>,
    ef_construction: Option<i64>,
    max_degree: Option<i64>,
    l_build: Option<i64>,
}

/// How the index finds near vectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Algorithm {
    Ivf { lists: i64 },
    Hnsw { m: i64, ef_construction: i64 },
    DiskAnn { max_degree: i64, l_build: i64 },
}

impl Algorithm {
    /// Reads the options of a vector field for its kind of index.
    pub(crate) fn read(kind: &IndexKind, options: Option<&Value>) -> Result<Self> {
        let options = match options {
            None | Some(Value::Null) => FieldOptions::default(),
            Some(Value::Object(options)) => read_options(options)?,
            Some(_) => {
                return wrong("The option 'azure_documentdb' of a vector field must be an object.");
            }
        };
        let FieldOptions {
            num_lists,
            m,
            ef_construction,
            max_degree,
            l_build,
        } = options;
        let (algorithm, others) = match kind {
            IndexKind::Hnsw => {
                let m = limited(m.unwrap_or(16), "m", 2, 100)?;
                let ef = ef_construction.unwrap_or(64);
                let ef_construction = limited(ef, "ef_construction", 2 * m, 1000)?;
                let others = [num_lists, max_degree, l_build];
                (Self::Hnsw { m, ef_construction }, others)
            }
            IndexKind::DiskAnn => {
                let max_degree = limited(max_degree.unwrap_or(32), "max_degree", 20, 2048)?;
                let l_build = limited(l_build.unwrap_or(50), "l_build", 10, 500)?;
                let algorithm = Self::DiskAnn {
                    max_degree,
                    l_build,
                };
                (algorithm, [num_lists, m, ef_construction])
            }
            _ => {
                let lists = limited(num_lists.unwrap_or(1), "num_lists", 1, i64::MAX)?;
                let others = [m.or(ef_construction), max_degree, l_build];
                (Self::Ivf { lists }, others)
            }
        };
        if others.iter().any(Option::is_some) {
            return unsupported(format!(
                "An option of 'azure_documentdb' does not belong to an index of the kind '{kind}'."
            ));
        }
        Ok(algorithm)
    }

    /// The name of the service.
    fn name(self) -> &'static str {
        match self {
            Self::Ivf { .. } => "vector-ivf",
            Self::Hnsw { .. } => "vector-hnsw",
            Self::DiskAnn { .. } => "vector-diskann",
        }
    }

    /// The numbers with the names of the service, and what the service takes when it does not show one.
    fn numbers(self) -> Vec<(&'static str, i64, Option<i64>)> {
        match self {
            Self::Ivf { lists } => vec![("numLists", lists, None)],
            Self::Hnsw { m, ef_construction } => vec![
                ("m", m, Some(16)),
                ("efConstruction", ef_construction, Some(64)),
            ],
            Self::DiskAnn {
                max_degree,
                l_build,
            } => vec![
                ("maxDegree", max_degree, Some(32)),
                ("lBuild", l_build, Some(50)),
            ],
        }
    }
}

/// The index of one vector field.
#[derive(Debug, Clone)]
pub(crate) struct VectorIndex {
    /// The name of the field in the documents.
    pub(crate) path: String,
    pub(crate) algorithm: Algorithm,
    /// `COS`, `IP` or `L2`.
    pub(crate) similarity: &'static str,
    dimensions: i64,
    name: String,
}

/// The same name as in the other versions of the framework.
fn index_name(collection: &str, path: &str, kind: &str) -> String {
    let digest = Sha256::digest(format!("{collection}\0{path}\0{kind}"));
    let digest = digest.iter().take(16).map(|byte| format!("{byte:02x}"));
    format!("af_{kind}_{}", digest.collect::<String>())
}

impl VectorIndex {
    pub(crate) fn new(
        collection: &str,
        path: &str,
        settings: &VectorField,
        algorithm: Algorithm,
    ) -> Result<Self> {
        let similarity = match settings.metric {
            Metric::DotProduct => "IP",
            Metric::EuclideanDistance => "L2",
            // The capabilities let no other metric through.
            _ => "COS",
        };
        Ok(Self {
            path: path.to_owned(),
            algorithm,
            similarity,
            dimensions: i64::try_from(settings.dimensions).or_else(|_| wrong("Too many."))?,
            name: index_name(collection, path, "vector"),
        })
    }

    fn check(&self, index: &Document) -> Result<()> {
        let options = ["cosmosSearch", "cosmosSearchOptions"].into_iter();
        let mut options = options.filter_map(|name| index.get_document(name).ok());
        let Some(options) = options.next() else {
            return wrong(
                "Existing Azure DocumentDB vector index is missing cosmosSearch options.",
            );
        };
        let numbers = self.algorithm.numbers();
        for name in options.keys() {
            let mut numbers = numbers.iter();
            let is_known = matches!(name.as_str(), "kind" | "similarity" | "dimensions")
                || numbers.any(|(known, ..)| known == name);
            // Another kind of index has other numbers, and the error below says it better.
            if !is_known && options.get_str("kind").ok() == Some(self.algorithm.name()) {
                return wrong(format!(
                    "Existing Azure DocumentDB vector index has unsupported option(s): {name}."
                ));
            }
        }
        let similarity = options.get_str("similarity").unwrap_or_default();
        let has = |(name, wanted, default): &(&str, i64, Option<i64>)| {
            number(options.get(name)).or(*default) == Some(*wanted)
        };
        let is_same = options.get_str("kind").ok() == Some(self.algorithm.name())
            && similarity.eq_ignore_ascii_case(self.similarity)
            && number(options.get("dimensions")) == Some(self.dimensions)
            && numbers.iter().all(has);
        if is_same {
            return Ok(());
        }
        wrong(format!(
            "Existing Azure DocumentDB vector index on '{}' is incompatible with the collection definition.",
            self.path
        ))
    }
}

fn number(value: Option<&Bson>) -> Option<i64> {
    match value? {
        Bson::Int32(number) => Some((*number).into()),
        Bson::Int64(number) => Some(*number),
        // A whole number has no point in its text.
        Bson::Double(number) => number.to_string().parse().ok(),
        _ => None,
    }
}

/// An index that a collection needs.
pub(crate) enum Index<'a> {
    Vector(&'a VectorIndex),
    /// The index for filters on a data field.
    Filter {
        path: &'a str,
        name: String,
    },
}

impl<'a> Index<'a> {
    pub(crate) fn filter(collection: &str, path: &'a str) -> Self {
        Self::Filter {
            path,
            name: index_name(collection, path, "filter"),
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::Vector(index) => &index.name,
            Self::Filter { name, .. } => name,
        }
    }

    fn model(&self) -> Document {
        match self {
            Self::Vector(index) => {
                let mut options = doc! {
                    "kind": index.algorithm.name(),
                    "dimensions": index.dimensions,
                    "similarity": index.similarity,
                };
                for (name, value, _) in index.algorithm.numbers() {
                    options.insert(name, value);
                }
                doc! {
                    "name": &index.name,
                    "key": { &index.path: "cosmosSearch" },
                    "cosmosSearchOptions": options,
                }
            }
            Self::Filter { path, name } => doc! { "name": name, "key": { *path: 1 } },
        }
    }

    fn has_key(&self, index: &Document) -> bool {
        let Ok(key) = index.get_document("key") else {
            return false;
        };
        let (path, is_same) = match self {
            Self::Vector(index) => {
                let value = key.get_str(&index.path);
                (index.path.as_str(), value.ok() == Some("cosmosSearch"))
            }
            Self::Filter { path, .. } => (*path, number(key.get(path)) == Some(1)),
        };
        key.len() == 1 && key.contains_key(path) && is_same
    }

    /// True when one of the indexes does the work of this one. An index of another program can have another name.
    fn is_in(&self, indexes: &[Document]) -> Result<bool> {
        for index in indexes {
            if !self.has_key(index) {
                if index.get_str("name").ok() == Some(self.name()) {
                    return wrong(format!(
                        "Existing Azure DocumentDB index '{}' has an incompatible key.",
                        self.name()
                    ));
                }
                continue;
            }
            match self {
                Self::Vector(vector) => vector.check(index)?,
                Self::Filter { path, .. } => check_filter(index, path)?,
            }
            return Ok(true);
        }
        Ok(false)
    }
}

/// An index that does not have all documents would hide some from a filter.
fn check_filter(index: &Document, path: &str) -> Result<()> {
    let is_off = |name: &str| matches!(index.get(name), None | Some(Bson::Boolean(false)));
    let others = ["partialFilterExpression", "expireAfterSeconds", "collation"];
    let is_plain =
        is_off("unique") && is_off("sparse") && !others.iter().any(|name| index.contains_key(name));
    if is_plain {
        return Ok(());
    }
    wrong(format!(
        "Existing Azure DocumentDB filter index on '{path}' has incompatible options."
    ))
}

/// The typed list of the driver leaves out the options for vectors.
async fn list(database: &Database, collection: &str) -> Result<Vec<Document>> {
    let command = doc! { "listIndexes": collection };
    read_all(STORE, database.run_cursor_command(command).await).await
}

/// Makes the indexes that are not there. It never changes one that is there.
pub(crate) async fn ensure(
    database: &Database,
    collection: &str,
    wanted: &[Index<'_>],
    max_time_ms: Option<i64>,
) -> Result<()> {
    let mut known = list(database, collection).await?;
    for index in wanted {
        if index.is_in(&known)? {
            continue;
        }
        let mut command = doc! { "createIndexes": collection, "indexes": [index.model()] };
        if let Some(limit) = max_time_ms {
            command.insert("maxTimeMS", limit);
        }
        if let Err(error) = database.run_command(command).await {
            let error = MongoError::of_driver(STORE, error);
            if !error.code().is_some_and(|code| RACES.contains(&code)) {
                return Err(error.into());
            }
        }
        known = list(database, collection).await?;
        if !index.is_in(&known)? {
            return Err(Error::new(
                ErrorKind::IntegrationInvalidResponse,
                format!(
                    "Azure DocumentDB did not expose the requested index '{}'.",
                    index.name()
                ),
            ));
        }
    }
    Ok(())
}
