//! What the fake service keeps, and how it answers.

use std::collections::BTreeMap;

use http::{HeaderMap, HeaderValue};
use serde_json::{Value, json};

use super::{Fake, Seen, Trouble, query, sql};

const NEXT: &str = "x-ms-continuation";

type Matches = fn(&Seen) -> bool;

pub(super) struct Stored {
    pub(super) partition: Vec<Value>,
    pub(super) document: Value,
    /// The part of the container.
    pub(super) part: usize,
}

pub(super) struct Table {
    pub(super) spec: Value,
    pub(super) documents: Vec<Stored>,
    pub(super) writes: u64,
}

pub(super) struct State {
    pub(super) databases: Vec<String>,
    pub(super) tables: BTreeMap<String, Table>,
    pub(super) seen: Vec<Seen>,
    pub(super) troubles: Vec<(Matches, Trouble)>,
    pub(super) parts: usize,
    pub(super) page: usize,
    pub(super) etag: u64,
    pub(super) is_strict: bool,
    pub(super) charge: String,
}

impl Fake {
    pub(super) fn answer(&self, seen: &Seen) -> (u16, HeaderMap, Value) {
        let mut state = self.lock();
        let parts: Vec<_> = seen.path.split('/').collect();
        let error = |status: u16| (status, HeaderMap::new(), json!({ "message": "fake" }));
        match (seen.method.as_str(), parts.as_slice()) {
            ("GET", ["dbs", name]) if state.databases.iter().any(|known| known == name) => {
                (200, HeaderMap::new(), json!({ "id": name }))
            }
            ("POST", ["dbs"]) => {
                let name = seen.body["id"].as_str().unwrap();
                if state.databases.iter().any(|known| known == name) {
                    return error(409);
                }
                state.databases.push(name.into());
                (201, HeaderMap::new(), seen.body.clone())
            }
            (_, ["dbs", name, ..]) if !state.databases.iter().any(|known| known == name) => {
                error(404)
            }
            ("POST", ["dbs", _, "colls"]) => {
                let name = seen.body["id"].as_str().unwrap();
                if state.tables.contains_key(name) {
                    return error(409);
                }
                state
                    .tables
                    .insert(name.into(), Table::new(seen.body.clone()));
                (201, HeaderMap::new(), seen.body.clone())
            }
            ("GET", ["dbs", _, "colls"]) => {
                let all: Vec<_> = state.tables.keys().cloned().collect();
                let start: usize = seen.header(NEXT).parse().unwrap_or(0);
                let page = all.iter().skip(start).take(state.page);
                let page: Vec<_> = page.map(|name| json!({ "id": name })).collect();
                let mut headers = HeaderMap::new();
                let next = start + page.len();
                if next < all.len() {
                    headers.insert(NEXT, HeaderValue::from(next));
                }
                (200, headers, json!({ "DocumentCollections": page }))
            }
            (_, ["dbs", _, "colls", name, ..]) if !state.tables.contains_key(*name) => error(404),
            ("GET", ["dbs", _, "colls", name]) => {
                (200, HeaderMap::new(), state.tables[*name].spec.clone())
            }
            ("DELETE", ["dbs", _, "colls", name]) => {
                state.tables.remove(*name);
                (204, HeaderMap::new(), Value::Null)
            }
            ("GET", ["dbs", _, "colls", _, "pkranges"]) => {
                let ranges: Vec<_> = (0..state.parts)
                    .map(|part| json!({ "id": part.to_string() }))
                    .collect();
                let body = json!({ "PartitionKeyRanges": ranges });
                (200, HeaderMap::new(), body)
            }
            ("POST", ["dbs", _, "colls", name, "docs"]) if seen.is_query() => {
                state.query(name, seen)
            }
            ("POST", ["dbs", _, "colls", name, "docs"]) if seen.is_batch() => {
                state.batch(name, seen)
            }
            other => panic!("the fake does not know {other:?}"),
        }
    }
}

impl Table {
    pub(super) fn new(spec: Value) -> Self {
        Self {
            spec,
            documents: Vec::new(),
            writes: 0,
        }
    }

    pub(super) fn key_of(&self, document: &Value) -> Vec<Value> {
        let paths = self.spec["partitionKey"]["paths"].as_array().unwrap();
        let value = |path: &Value| document[path.as_str().unwrap().trim_start_matches('/')].clone();
        paths.iter().map(value).collect()
    }

    pub(super) fn add(
        &mut self,
        partition: Vec<Value>,
        mut document: Value,
        etag: String,
        parts: usize,
    ) {
        as_kept(&mut document);
        document["_etag"] = etag.into();
        self.writes += 1;
        let text = json!(partition).to_string();
        let part = text.bytes().map(usize::from).sum::<usize>() % parts;
        self.documents.push(Stored {
            partition,
            document,
            part,
        });
    }
}

/// The service keeps numbers with 53 bits, and it writes a whole number without a point.
fn as_kept(value: &mut Value) {
    match value {
        Value::Number(number) => {
            let number = number.as_f64().unwrap();
            let whole = format!("{number:.0}").parse::<i64>().ok();
            *value = match whole {
                Some(whole) if number.fract() == 0.0 => json!(whole),
                _ => json!(number),
            };
        }
        Value::Array(list) => list.iter_mut().for_each(as_kept),
        Value::Object(map) => map.values_mut().for_each(as_kept),
        _ => {}
    }
}

impl State {
    pub(super) fn next_etag(&mut self) -> String {
        self.etag += 1;
        format!("\"etag-{}\"", self.etag)
    }

    fn query(&self, name: &str, seen: &Seen) -> (u16, HeaderMap, Value) {
        let table = &self.tables[name];
        let part = seen.header("x-ms-documentdb-partitionkeyrangeid");
        let key = seen.partition();
        assert!(
            key.is_array() == part.is_empty(),
            "one partition or one part"
        );
        let visible = table
            .documents
            .iter()
            .filter(|stored| match key.as_array() {
                Some(key) => stored.partition == *key,
                None => stored.part.to_string() == part,
            });
        let (text, parameters) = (seen.query(), &seen.body["parameters"]);
        let visible = visible.map(|stored| &stored.document);
        let found = if text.contains(" VALUE {") {
            query::run(text, parameters, visible, &table.spec)
        } else {
            sql::run(text, parameters, visible)
        };
        let start: usize = seen.header(NEXT).parse().unwrap_or(0);
        let wanted: i64 = seen.header("x-ms-max-item-count").parse().unwrap();
        let size = usize::try_from(wanted).unwrap_or(usize::MAX).min(self.page);
        let page: Vec<_> = found.iter().skip(start).take(size).cloned().collect();
        let mut headers = Self::session(table, part);
        headers.insert("x-ms-request-charge", self.charge.parse().unwrap());
        headers.insert("x-ms-activity-id", HeaderValue::from_static("activity"));
        let next = start + page.len();
        if next < found.len() {
            headers.insert(NEXT, HeaderValue::from(next));
        }
        (200, headers, json!({ "Documents": page }))
    }

    fn session(table: &Table, part: &str) -> HeaderMap {
        let part = if part.is_empty() { "0" } else { part };
        let token = format!("{part}:-1#{}", table.writes);
        HeaderMap::from_iter([(
            http::HeaderName::from_static("x-ms-session-token"),
            HeaderValue::from_str(&token).unwrap(),
        )])
    }

    fn batch(&mut self, name: &str, seen: &Seen) -> (u16, HeaderMap, Value) {
        let operations = seen.body.as_array().unwrap().clone();
        let bytes = seen.body.to_string().len();
        assert!(
            !operations.is_empty() && operations.len() <= 100,
            "the limit of the service"
        );
        if bytes > 2 * 1024 * 1024 {
            return (413, HeaderMap::new(), json!({ "message": "fake" }));
        }
        let partition = seen.partition().as_array().unwrap().clone();
        let (parts, is_strict) = (self.parts, self.is_strict);
        let etags: Vec<_> = operations.iter().map(|_| self.next_etag()).collect();
        let table = self.tables.get_mut(name).unwrap();
        let mut results = Vec::new();
        // Everything happens on a copy, so a failed batch changes nothing.
        let before: Vec<_> = table
            .documents
            .iter()
            .map(|stored| {
                (
                    stored.partition.clone(),
                    stored.document.clone(),
                    stored.part,
                )
            })
            .collect();
        for (operation, etag) in operations.iter().zip(etags) {
            let body = &operation["resourceBody"];
            let id = operation.get("id").unwrap_or(&body["id"]);
            let same =
                |stored: &Stored| stored.partition == partition && stored.document["id"] == *id;
            let place = table.documents.iter().position(same);
            let is_read = operation["operationType"] == "Read";
            let condition = operation.get("ifMatch").filter(|_| is_strict || !is_read);
            let fits = |place: usize| {
                condition.is_none_or(|etag| table.documents[place].document["_etag"] == *etag)
            };
            let (status, body) = match (operation["operationType"].as_str().unwrap(), place) {
                ("Create", Some(_)) => (409, None),
                ("Create" | "Upsert", None) => {
                    assert_eq!(
                        table.key_of(body),
                        partition,
                        "a document of another partition"
                    );
                    table.add(partition.clone(), body.clone(), etag.clone(), parts);
                    (201, None)
                }
                (_, None) => (404, None),
                (_, Some(place)) if !fits(place) => (412, None),
                ("Read", Some(place)) => (200, Some(table.documents[place].document.clone())),
                ("Delete", Some(place)) => {
                    table.documents.remove(place);
                    (204, None)
                }
                ("Replace" | "Upsert", Some(place)) => {
                    let mut body = body.clone();
                    as_kept(&mut body);
                    body["_etag"] = etag.clone().into();
                    table.documents[place].document = body;
                    table.writes += 1;
                    (200, None)
                }
                other => panic!("the fake does not know {other:?}"),
            };
            if status >= 400 {
                let failed = results.len();
                let result = |index| {
                    if index == failed {
                        json!({ "statusCode": status, "requestCharge": 1.0 })
                    } else {
                        json!({ "statusCode": 424, "requestCharge": 0.0 })
                    }
                };
                let old = before
                    .into_iter()
                    .map(|(partition, document, part)| Stored {
                        partition,
                        document,
                        part,
                    });
                table.documents = old.collect();
                let results: Vec<_> = (0..operations.len()).map(result).collect();
                return (207, HeaderMap::new(), results.into());
            }
            // A read gives the `ETag` of the document as it is.
            let etag = match &body {
                Some(document) => document["_etag"].clone(),
                None => etag.into(),
            };
            results.push(json!({ "statusCode": status, "eTag": etag, "resourceBody": body }));
        }
        let table = &self.tables[name];
        (200, Self::session(table, ""), results.into())
    }
}
