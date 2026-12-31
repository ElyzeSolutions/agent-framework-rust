//! A small search service that keeps its indexes in memory.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use agent_framework_vectors::testing::{Answer, FakeService, Seen};
use serde_json::{Map, Value, json};

use super::odata::{parse, words};

struct Index {
    info: Value,
    documents: BTreeMap<String, Value>,
}

type Indexes = BTreeMap<String, Index>;

fn bad(status: u16, text: &str) -> Answer {
    Answer::Json(status, json!({ "error": { "code": "", "message": text } }))
}

/// The service.
pub fn server() -> FakeService {
    let indexes = Arc::new(Mutex::new(Indexes::new()));
    FakeService::new(move |seen| answer(&mut indexes.lock().unwrap(), seen))
}

fn answer(indexes: &mut Indexes, seen: &Seen) -> Answer {
    if seen.param("api-version").is_none() {
        return bad(400, "there is no version");
    }
    let parts = seen.parts();
    let first = parts[0].as_str();
    if first == "indexes" {
        return match seen.method.as_str() {
            "GET" => {
                let names: Vec<_> = indexes.keys().map(|name| json!({ "name": name })).collect();
                Answer::Json(200, json!({ "value": names }))
            }
            _ => create(indexes, &seen.body),
        };
    }
    let name = first
        .strip_prefix("indexes('")
        .and_then(|rest| rest.strip_suffix("')"))
        .unwrap();
    let Some(index) = indexes.get_mut(name) else {
        return bad(404, "there is no index");
    };
    match (seen.method.as_str(), parts.get(2).map(String::as_str)) {
        ("GET", None) => Answer::Json(200, index.info.clone()),
        ("DELETE", None) => {
            indexes.remove(name);
            Answer::Json(204, Value::Null)
        }
        ("POST", Some("search.index")) => index.write(&seen.body),
        ("POST", Some("search.post.search")) => index
            .search(&seen.body)
            .unwrap_or_else(|text| bad(400, &text)),
        _ => bad(404, "there is no such operation"),
    }
}

fn create(indexes: &mut Indexes, info: &Value) -> Answer {
    let name = info["name"].as_str().unwrap();
    if indexes.contains_key(name) {
        return bad(409, "the index is there");
    }
    let index = Index {
        info: info.clone(),
        documents: BTreeMap::new(),
    };
    indexes.insert(name.to_owned(), index);
    Answer::Json(201, info.clone())
}

impl Index {
    fn fields(&self) -> &Vec<Value> {
        self.info["fields"].as_array().unwrap()
    }

    fn field(&self, name: &str) -> Result<&Value, String> {
        let mut fields = self.fields().iter();
        let field = fields.find(|field| field["name"] == name);
        field.ok_or_else(|| format!("there is no field {name}"))
    }

    fn need(&self, name: &str, right: &str) -> Result<(), String> {
        if self.field(name)?[right] == true {
            return Ok(());
        }
        Err(format!("the field {name} is not {right}"))
    }

    fn key_name(&self) -> String {
        let mut fields = self.fields().iter();
        let key = fields.find(|field| field["key"] == true).unwrap();
        key["name"].as_str().unwrap().to_owned()
    }

    fn write(&mut self, body: &Value) -> Answer {
        let actions = body["value"].as_array().unwrap();
        if actions.is_empty() || actions.len() > 1000 {
            return bad(400, "wrong number of actions");
        }
        let key_name = self.key_name();
        let mut results = Vec::new();
        for action in actions {
            let mut document = action.clone();
            let action = document.as_object_mut().unwrap().remove("@search.action");
            let key = document[&key_name].as_str().unwrap().to_owned();
            if action == Some(json!("delete")) {
                self.documents.remove(&key);
            } else {
                for name in document.as_object().unwrap().keys() {
                    if let Err(text) = self.field(name) {
                        return bad(400, &text);
                    }
                }
                self.documents.insert(key.clone(), document);
            }
            results.push(
                json!({ "key": key, "status": true, "errorMessage": null, "statusCode": 200 }),
            );
        }
        Answer::Json(200, json!({ "value": results }))
    }

    fn search(&self, body: &Value) -> Result<Answer, String> {
        let mut found: Vec<&Value> = self.documents.values().collect();
        if let Some(filter) = body["filter"].as_str() {
            let filter = parse(filter)?;
            for name in filter.fields() {
                self.need(name, "filterable")?;
            }
            found.retain(|document| filter.fits(document));
        }
        let mut lists = Vec::new();
        for query in body["vectorQueries"].as_array().into_iter().flatten() {
            lists.push(self.nearest(&found, query)?);
        }
        let text = body["search"].as_str().unwrap_or_default();
        if !lists.is_empty() && !text.is_empty() {
            lists.push(self.with_words(&found, text, body)?);
        }
        let mut found: Vec<(f64, &Value)> = match lists.as_slice() {
            [] => found.into_iter().map(|document| (1.0, document)).collect(),
            [only] => only.clone(),
            lists => join(lists, &self.key_name()),
        };
        if let Some(order) = body["orderby"].as_str() {
            self.sort(&mut found, order)?;
        }
        let number = |name: &str| usize::try_from(body[name].as_u64().unwrap_or(50)).unwrap();
        let (top, skip) = (number("top"), body["skip"].as_u64().unwrap_or(0));
        let page = found.iter().skip(usize::try_from(skip).unwrap());
        // The service gives at most 1000 documents in one answer.
        let page: Vec<_> = page.take(top.min(1000)).collect();
        let mut answer = json!({});
        if top > 1000 && page.len() == 1000 {
            let mut next = body.clone();
            next["top"] = json!(top - 1000);
            next["skip"] = json!(skip + 1000);
            answer["@search.nextPageParameters"] = next;
        }
        let mut documents = Vec::new();
        for (score, document) in page {
            documents.push(self.show(*score, document, body["select"].as_str().unwrap())?);
        }
        answer["value"] = documents.into();
        Ok(Answer::Json(200, answer))
    }

    fn show(&self, score: f64, document: &Value, select: &str) -> Result<Value, String> {
        let mut shown = Map::from_iter([("@search.score".to_owned(), json!(score))]);
        for name in select.split(',') {
            if self.field(name)?["retrievable"] == false {
                return Err(format!("the field {name} is not retrievable"));
            }
            shown.insert(name.to_owned(), document[name].clone());
        }
        Ok(shown.into())
    }

    fn nearest<'a>(
        &self,
        documents: &[&'a Value],
        query: &Value,
    ) -> Result<Vec<(f64, &'a Value)>, String> {
        let name = query["fields"].as_str().unwrap();
        let field = self.field(name)?;
        let wanted = numbers(&query["vector"]);
        if json!(wanted.len()) != field["dimensions"] {
            return Err("wrong dimensions".to_owned());
        }
        let search = &self.info["vectorSearch"];
        let algorithm = json!(format!("{name}_algorithm"));
        let mut algorithms = search["algorithms"].as_array().unwrap().iter();
        let algorithm = algorithms.find(|it| it["name"] == algorithm).unwrap();
        let metric = [
            &algorithm["hnswParameters"],
            &algorithm["exhaustiveKnnParameters"],
        ]
        .into_iter()
        .find_map(|settings| settings["metric"].as_str())
        .unwrap();
        let mut found: Vec<_> = documents
            .iter()
            .filter(|document| document[name].is_array())
            .map(|document| (score(metric, &wanted, &numbers(&document[name])), *document))
            .collect();
        if let Some(threshold) = query["threshold"]["value"].as_f64() {
            found.retain(|(score, _)| *score >= threshold);
        }
        found.sort_by(|(left, _), (right, _)| right.total_cmp(left));
        found.truncate(usize::try_from(query["k"].as_u64().unwrap()).unwrap());
        Ok(found)
    }

    fn with_words<'a>(
        &self,
        documents: &[&'a Value],
        text: &str,
        body: &Value,
    ) -> Result<Vec<(f64, &'a Value)>, String> {
        let wanted = words(text);
        let names: Vec<_> = body["searchFields"].as_str().unwrap().split(',').collect();
        for name in &names {
            self.need(name, "searchable")?;
        }
        let count = |document: &Value| {
            let there = names
                .iter()
                .flat_map(|name| words(document[name].as_str().unwrap_or("")));
            there.filter(|word| wanted.contains(word)).count()
        };
        let mut found: Vec<_> = documents
            .iter()
            .map(|document| {
                (
                    f64::from(u32::try_from(count(document)).unwrap()),
                    *document,
                )
            })
            .filter(|(score, _)| *score > 0.0)
            .collect();
        found.sort_by(|(left, _), (right, _)| right.total_cmp(left));
        Ok(found)
    }

    fn sort(&self, found: &mut [(f64, &Value)], order: &str) -> Result<(), String> {
        let mut parts = Vec::new();
        for part in order.split(',') {
            let (name, direction) = part.split_once(' ').unwrap();
            self.need(name, "sortable")?;
            parts.push((name, direction == "desc"));
        }
        found.sort_by(|(_, left), (_, right)| {
            let orders = parts.iter().map(|(name, is_down)| {
                let order = compare(&left[name], &right[name]);
                if *is_down { order.reverse() } else { order }
            });
            orders.fold(Ordering::Equal, Ordering::then)
        });
        Ok(())
    }
}

fn numbers(vector: &Value) -> Vec<f64> {
    let numbers = vector.as_array().into_iter().flatten();
    numbers.map(|number| number.as_f64().unwrap()).collect()
}

/// Null is the smallest value.
fn compare(left: &Value, right: &Value) -> Ordering {
    match (left.as_f64().zip(right.as_f64()), left, right) {
        (Some((left, right)), ..) => left.total_cmp(&right),
        (_, Value::String(left), Value::String(right)) => left.cmp(right),
        _ => (!left.is_null()).cmp(&!right.is_null()),
    }
}

/// The formula of the service: 1 for the same vector, and less for a bigger distance.
fn score(metric: &str, left: &[f64], right: &[f64]) -> f64 {
    let pairs = || left.iter().zip(right);
    let dot = |left: &[f64], right: &[f64]| -> f64 {
        left.iter()
            .zip(right)
            .map(|(left, right)| left * right)
            .sum()
    };
    let distance = match metric {
        "cosine" => {
            let length = (dot(left, left) * dot(right, right)).sqrt();
            1.0 - dot(left, right) / length
        }
        "euclidean" => pairs()
            .map(|(left, right)| (left - right).powi(2))
            .sum::<f64>()
            .sqrt(),
        "dotProduct" => return dot(left, right),
        other => panic!("{other} is not a metric"),
    };
    1.0 / (1.0 + distance)
}

/// Joins lists by the places of their documents, as the service does for a hybrid search.
fn join<'a>(lists: &[Vec<(f64, &'a Value)>], key_name: &str) -> Vec<(f64, &'a Value)> {
    let mut scores: BTreeMap<&str, (f64, &Value)> = BTreeMap::new();
    for list in lists {
        for (place, (_, document)) in (1_u32..).zip(list) {
            let key = document[key_name].as_str().unwrap();
            scores.entry(key).or_insert((0.0, document)).0 += 1.0 / (60.0 + f64::from(place));
        }
    }
    let mut found: Vec<_> = scores.into_values().collect();
    found.sort_by(|(left, _), (right, _)| right.total_cmp(left));
    found
}
