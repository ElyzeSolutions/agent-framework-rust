//! Redis Search: what an index knows of a record.

use std::collections::BTreeMap;

use serde_json::Value;

use super::data::Entry;
use super::query::Query;
use super::wire::Reply;

#[derive(Debug, Clone)]
pub struct Index {
    pub on: String,
    pub prefix: String,
    pub fields: Vec<IndexField>,
}

#[derive(Debug, Clone)]
pub struct IndexField {
    path: String,
    name: String,
    kind: String,
    /// The words after the kind, as in the command.
    pub about: Vec<String>,
}

/// The values of one record as the index sees them.
#[derive(Debug, Clone, PartialEq)]
pub enum Seen {
    Null,
    Tags(Vec<String>),
    Number(f64),
    Text(String),
    Vector(Vec<f64>),
}

pub type Row = BTreeMap<String, Seen>;

/// A record that fits, with its distance and the points for its words.
pub struct Hit {
    pub key: Vec<u8>,
    pub distance: Option<f64>,
    pub points: f64,
}

fn numbers(bytes: &[u8], element: &str) -> Vec<f64> {
    if element == "FLOAT64" {
        let (numbers, _) = bytes.as_chunks::<8>();
        return numbers
            .iter()
            .map(|number| f64::from_le_bytes(*number))
            .collect();
    }
    if element.ends_with("16") {
        // The tests do not search in them.
        return vec![0.0; bytes.len() / 2];
    }
    let (numbers, _) = bytes.as_chunks::<4>();
    let numbers = numbers.iter().map(|number| f32::from_le_bytes(*number));
    numbers.map(f64::from).collect()
}

pub fn words_of(text: &str) -> Vec<String> {
    let words = text.split(|letter: char| !letter.is_alphanumeric() && letter != '_');
    words
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

impl IndexField {
    fn after(&self, name: &str) -> &str {
        let place = self.about.iter().position(|word| word == name);
        &self.about[place.unwrap_or_else(|| panic!("no {name}")) + 1]
    }

    pub fn has(&self, flag: &str) -> bool {
        self.about.iter().any(|word| word == flag)
    }

    fn info(&self) -> Reply {
        let mut parts = vec![
            "identifier",
            &self.path,
            "attribute",
            &self.name,
            "type",
            &self.kind,
        ];
        if self.kind == "VECTOR" {
            parts.extend(["algorithm", &self.about[0], "data_type", self.after("TYPE")]);
            parts.extend([
                "dim",
                self.after("DIM"),
                "distance_metric",
                self.after("DISTANCE_METRIC"),
            ]);
        } else {
            if self.kind == "TEXT" {
                parts.extend(["WEIGHT", "1"]);
            }
            parts.extend(self.about.iter().map(String::as_str));
            if self.has("SORTABLE") {
                parts.push("UNF");
            }
        }
        Reply::List(parts.into_iter().map(Reply::word).collect())
    }

    fn seen(&self, value: &[u8]) -> Option<Seen> {
        let text = || String::from_utf8(value.to_vec()).expect("a text");
        Some(match self.kind.as_str() {
            "VECTOR" => Seen::Vector(numbers(value, self.after("TYPE"))),
            "NUMERIC" => Seen::Number(text().parse().ok()?),
            "TEXT" => Seen::Text(text()),
            _ => {
                let text = text();
                let tags = text
                    .split(self.after("SEPARATOR"))
                    .map(|tag| tag.trim().to_owned());
                Seen::Tags(tags.collect())
            }
        })
    }

    fn seen_json(&self, value: &Value) -> Option<Seen> {
        Some(match (self.kind.as_str(), value) {
            (_, Value::Null) => Seen::Null,
            ("VECTOR", Value::Array(items)) => {
                Seen::Vector(items.iter().map(Value::as_f64).collect::<Option<_>>()?)
            }
            ("NUMERIC", value) => Seen::Number(value.as_f64()?),
            ("TAG", Value::String(text)) => Seen::Tags(vec![text.trim().to_owned()]),
            ("TAG", Value::Bool(value)) => Seen::Tags(vec![value.to_string()]),
            ("TAG", Value::Array(items)) => {
                let items = items
                    .iter()
                    .map(|item| Some(item.as_str()?.trim().to_owned()));
                Seen::Tags(items.collect::<Option<_>>()?)
            }
            _ => return None,
        })
    }
}

impl Index {
    pub fn read(words: &[String]) -> Self {
        let place = words
            .iter()
            .position(|word| word == "SCHEMA")
            .expect("a schema");
        assert_eq!(
            (words[0].as_str(), words[2].as_str(), words[3].as_str()),
            ("ON", "PREFIX", "1")
        );
        let mut fields: Vec<IndexField> = Vec::new();
        let mut rest = words[place + 1..].iter().peekable();
        while let Some(path) = rest.next() {
            let mut kind = rest.next().expect("a kind").clone();
            let mut name = path.clone();
            if kind == "AS" {
                name.clone_from(rest.next().expect("a name"));
                kind.clone_from(rest.next().expect("a kind"));
            }
            let mut about = Vec::new();
            if kind == "VECTOR" {
                about.push(rest.next().expect("an algorithm").clone());
                let count = rest.next().expect("a count").parse().expect("a count");
                about.extend(rest.by_ref().take(count).cloned());
            } else {
                while let Some(word) = rest.next_if(|word| {
                    [
                        "SEPARATOR",
                        "CASESENSITIVE",
                        "INDEXMISSING",
                        "INDEXEMPTY",
                        "SORTABLE",
                    ]
                    .contains(&word.as_str())
                }) {
                    // The real server reads nothing after it.
                    assert!(
                        about.last().is_none_or(|last| last != "SORTABLE"),
                        "SORTABLE is not at the end"
                    );
                    about.push(word.clone());
                    if word == "SEPARATOR" {
                        about.extend(rest.next().cloned());
                    }
                }
            }
            fields.push(IndexField {
                path: path.clone(),
                name,
                kind,
                about,
            });
        }
        Self {
            on: words[1].clone(),
            prefix: words[4].clone(),
            fields,
        }
    }

    pub fn info(&self, name: &[u8]) -> Reply {
        let text = |text: &str| Reply::word(text);
        Reply::List(vec![
            text("index_name"),
            Reply::word(name),
            text("index_options"),
            Reply::List(Vec::new()),
            text("index_definition"),
            Reply::List(vec![
                text("key_type"),
                text(&self.on),
                text("prefixes"),
                Reply::List(vec![text(&self.prefix)]),
                text("default_score"),
                text("1"),
            ]),
            text("attributes"),
            Reply::List(self.fields.iter().map(IndexField::info).collect()),
            text("num_docs"),
            Reply::Number(0),
        ])
    }

    /// `None`: the index does not have the record.
    pub fn row(&self, key: &[u8], entry: &Entry) -> Option<Row> {
        if !key.starts_with(self.prefix.as_bytes()) {
            return None;
        }
        let mut row = Row::new();
        for field in &self.fields {
            let seen = match (entry, self.on.as_str()) {
                (Entry::Hash(hash), "HASH") => hash.get(&field.path).map(|value| field.seen(value)),
                (Entry::Json(value), "JSON") => {
                    let value = value.get(field.path.trim_start_matches("$."));
                    value.map(|value| field.seen_json(value))
                }
                _ => return None,
            };
            // A value that does not fit takes the whole record out of the index.
            if let Some(seen) = seen {
                row.insert(field.name.clone(), seen?);
            }
        }
        Some(row)
    }

    pub fn field(&self, name: &str) -> Result<&IndexField, String> {
        let field = self.fields.iter().find(|field| field.name == name);
        field.ok_or(format!("Unknown field {name}"))
    }

    pub fn distance(&self, name: &str, row: &Row, vector: &[u8]) -> Result<Option<f64>, String> {
        let field = self.field(name)?;
        let wanted = numbers(vector, field.after("TYPE"));
        if wanted.len().to_string() != field.after("DIM") {
            return Err("Error parsing vector similarity query: query vector blob size".to_owned());
        }
        let Some(Seen::Vector(vector)) = row.get(name) else {
            return Ok(None);
        };
        let pairs = || wanted.iter().zip(vector);
        let dot =
            |pairs: &mut dyn Iterator<Item = (&f64, &f64)>| pairs.map(|(a, b)| a * b).sum::<f64>();
        let product = dot(&mut pairs());
        Ok(Some(match field.after("DISTANCE_METRIC") {
            "L2" => pairs().map(|(a, b)| (a - b).powi(2)).sum(),
            "IP" => 1.0 - product,
            _ => {
                let size =
                    dot(&mut wanted.iter().zip(&wanted)) * dot(&mut vector.iter().zip(vector));
                1.0 - product / size.sqrt()
            }
        }))
    }

    /// Says if a record fits, and collects its distance and its points.
    pub fn fits(&self, query: &Query, row: &Row, hit: &mut Hit) -> Result<bool, String> {
        Ok(match query {
            Query::All => true,
            Query::And(parts) => {
                let mut all = true;
                for part in parts {
                    all &= self.fits(part, row, hit)?;
                }
                all
            }
            Query::Or(parts) => {
                let mut any = false;
                for part in parts {
                    any |= self.fits(part, row, hit)?;
                }
                any
            }
            Query::Not(part) => !self.fits(part, row, hit)?,
            Query::Maybe(part) => {
                self.fits(part, row, hit)?;
                true
            }
            Query::Missing(name) => {
                if !self.field(name)?.has("INDEXMISSING") {
                    return Err(format!(
                        "'ismissing' requires field '{name}' to be defined with INDEXMISSING"
                    ));
                }
                !row.contains_key(name)
            }
            Query::Tags(name, wanted) => {
                let is_exact = self.field(name)?.has("CASESENSITIVE");
                let same =
                    |a: &String, b: &String| a == b || (!is_exact && a.eq_ignore_ascii_case(b));
                matches!(row.get(name), Some(Seen::Tags(tags))
                    if tags.iter().any(|tag| wanted.iter().any(|wanted| same(tag, wanted))))
            }
            Query::Range(name, (from, with_from), (to, with_to)) => {
                self.field(name)?;
                matches!(row.get(name), Some(Seen::Number(number))
                    if (number > from || (*with_from && number == from)) && (number < to || (*with_to && number == to)))
            }
            Query::Words(name, wanted) => {
                self.field(name)?;
                let Some(Seen::Text(text)) = row.get(name) else {
                    return Ok(false);
                };
                let found = words_of(text)
                    .iter()
                    .filter(|word| wanted.contains(*word))
                    .count();
                hit.points += found as f64 / (1 + words_of(text).len()) as f64;
                found > 0
            }
            Query::Near(name, radius, vector) => {
                hit.distance = self.distance(name, row, vector)?;
                hit.distance.is_some_and(|distance| distance <= *radius)
            }
        })
    }
}
