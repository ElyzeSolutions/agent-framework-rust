//! Indexes of Redis Search: how to make one, and what the server says about one.

#[cfg(feature = "vectors")]
mod all;
mod info;

use agent_framework_types::Result;
use redis::{Cmd, cmd};

#[cfg(feature = "vectors")]
pub(crate) use all::{all_indexes, delete};
pub(crate) use info::{read, remove, text};

use crate::RedisConnection;
use crate::error::wrong;

/// Between the items of a tag. A text of a person does not have it.
pub(crate) const SEPARATOR: &str = "\u{1f}";

const LONGEST_FIELD: usize = 128;

/// How a record is kept. The search of Redis knows these two forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Storage {
    /// A hash with one entry for each field. Vectors are small there. It has no null: a record with a null is refused.
    #[default]
    Hash,
    /// A JSON document. It keeps null and empty lists. The server needs `RedisJSON`.
    Json,
}

impl Storage {
    /// The name in a command.
    fn as_str(self) -> &'static str {
        match self {
            Self::Hash => "HASH",
            Self::Json => "JSON",
        }
    }
}

/// What an index has to be.
#[derive(Debug, PartialEq)]
pub(crate) struct Schema {
    pub(crate) storage: Storage,
    /// What the keys of its records start with.
    pub(crate) prefix: String,
    pub(crate) fields: Vec<IndexField>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct IndexField {
    pub(crate) name: String,
    /// Where the value is in a record.
    pub(crate) path: String,
    pub(crate) kind: FieldKind,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FieldKind {
    /// Whole texts.
    Tag(Tag),
    /// Words.
    Text,
    /// Numbers, with an order.
    Number,
    Vector(VectorIndex),
}

/// How the server keeps whole texts.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Tag {
    pub(crate) separator: String,
    /// `A` and `a` are not the same.
    pub(crate) is_exact: bool,
    /// It also finds the records without a value, and the ones with an empty text.
    pub(crate) finds_nothing: bool,
    pub(crate) is_sortable: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct VectorIndex {
    pub(crate) algorithm: &'static str,
    pub(crate) element: &'static str,
    pub(crate) dimensions: usize,
    pub(crate) metric: &'static str,
}

/// Checks that an index can be there.
pub(crate) fn check_connection(connection: &RedisConnection) -> Result<()> {
    if !connection.is_resp2() {
        return wrong("Redis Search needs a connection with the RESP protocol 2 here.");
    }
    if connection.database() != 0 {
        return wrong(
            "Vectors and memories require database 0; Redis Search cannot index other databases.",
        );
    }
    Ok(())
}

/// The names of the fields are also names in a query. This rule leaves no sign that could mean something there.
pub(crate) fn is_field_name(name: &str) -> bool {
    let is_first = |letter: char| letter.is_ascii_alphabetic() || letter == '_';
    name.len() <= LONGEST_FIELD
        && name.starts_with(is_first)
        && name
            .chars()
            .all(|letter| is_first(letter) || letter.is_ascii_digit())
}

impl Schema {
    /// The order of the fields does not matter.
    pub(crate) fn sorted(mut self) -> Self {
        let by_name = |left: &IndexField, right: &IndexField| left.name.cmp(&right.name);
        self.fields.sort_unstable_by(by_name);
        self
    }

    /// The command that makes the index.
    pub(crate) fn create(&self, index: &str) -> Cmd {
        let mut command = cmd("FT.CREATE");
        command.arg(index).arg("ON").arg(self.storage.as_str());
        command.arg("PREFIX").arg(1).arg(&self.prefix).arg("SCHEMA");
        for field in &self.fields {
            command.arg(&field.path);
            if self.storage == Storage::Json {
                command.arg("AS").arg(&field.name);
            }
            match &field.kind {
                FieldKind::Tag(tag) => {
                    command.arg("TAG").arg("SEPARATOR").arg(&tag.separator);
                    if tag.is_exact {
                        command.arg("CASESENSITIVE");
                    }
                    if tag.finds_nothing {
                        command.arg("INDEXMISSING").arg("INDEXEMPTY");
                    }
                    // The server takes it only at the end.
                    if tag.is_sortable {
                        command.arg("SORTABLE");
                    }
                }
                FieldKind::Text => {
                    command.arg("TEXT");
                }
                FieldKind::Number => {
                    command.arg("NUMERIC").arg("INDEXMISSING").arg("SORTABLE");
                }
                FieldKind::Vector(vector) => {
                    command.arg("VECTOR").arg(vector.algorithm).arg(6);
                    command.arg("TYPE").arg(vector.element);
                    command.arg("DIM").arg(vector.dimensions);
                    command.arg("DISTANCE_METRIC").arg(vector.metric);
                }
            }
        }
        command
    }
}
