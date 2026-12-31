//! A small Qdrant server that keeps its points in memory.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use agent_framework_vectors::testing::{Answer, FakeService, Seen};
use serde_json::{Map, Value, json};

/// Numbers come before UUIDs, as on the server.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Id {
    Number(u64),
    Uuid(String),
}

impl Id {
    fn read(value: &Value) -> Self {
        match value {
            Value::String(text) => Self::Uuid(text.clone()),
            number => Self::Number(number.as_u64().expect("an id has no sign")),
        }
    }

    fn json(&self) -> Value {
        match self {
            Self::Number(number) => json!(number),
            Self::Uuid(text) => json!(text),
        }
    }
}

struct Point {
    payload: Value,
    vectors: Map<String, Value>,
}

/// One collection.
pub struct Table {
    /// Its description, as the server shows it.
    pub info: Value,
    points: BTreeMap<Id, Point>,
}

type Tables = Arc<Mutex<BTreeMap<String, Table>>>;

/// The server and what it keeps.
#[derive(Clone)]
pub struct Server {
    pub service: FakeService,
    pub tables: Tables,
}

#[expect(clippy::needless_pass_by_value, reason = "short calls")]
fn good(result: Value) -> Answer {
    Answer::Json(
        200,
        json!({ "result": result, "status": "ok", "time": 0.1 }),
    )
}

fn bad(status: u16, text: &str) -> Answer {
    Answer::Json(status, json!({ "status": { "error": text } }))
}

fn done() -> Answer {
    good(json!({ "operation_id": 1, "status": "completed" }))
}

impl Server {
    pub fn new() -> Self {
        let tables = Tables::default();
        let kept = Arc::clone(&tables);
        let service = FakeService::new(move |seen| answer(&mut kept.lock().unwrap(), seen));
        Self { service, tables }
    }

    /// Makes a collection past the store.
    pub fn create(&self, name: &str, body: &Value) {
        let table = Table::new(body);
        self.tables.lock().unwrap().insert(name.to_owned(), table);
    }

    /// Writes a point past the store.
    pub fn put(&self, name: &str, id: u64, payload: Value) {
        let mut tables = self.tables.lock().unwrap();
        let vectors = Map::new();
        let point = Point { payload, vectors };
        tables
            .get_mut(name)
            .unwrap()
            .points
            .insert(Id::Number(id), point);
    }

    /// The payload of a point.
    pub fn payload(&self, name: &str, id: u64) -> Value {
        self.tables.lock().unwrap()[name].points[&Id::Number(id)]
            .payload
            .clone()
    }

    pub fn vector_names(&self, name: &str, id: u64) -> Vec<String> {
        let tables = self.tables.lock().unwrap();
        let point = &tables[name].points[&Id::Number(id)];
        let mut names: Vec<_> = point.vectors.keys().cloned().collect();
        names.sort();
        names
    }

    /// The ids of the points that fit a filter in the form of Qdrant.
    pub fn matches(&self, name: &str, filter: &Value) -> Vec<Value> {
        let tables = self.tables.lock().unwrap();
        let points = tables[name].points.iter();
        points
            .filter(|(id, point)| fits(filter, id, &point.payload))
            .map(|(id, _)| id.json())
            .collect()
    }
}

impl Table {
    fn new(body: &Value) -> Self {
        let vectors = body["vectors"].clone();
        Self {
            info: json!({
                "status": "green",
                "config": { "params": { "vectors": vectors }, "hnsw_config": { "m": 16 } },
                "payload_schema": {},
            }),
            points: BTreeMap::new(),
        }
    }
}

fn answer(tables: &mut BTreeMap<String, Table>, seen: &Seen) -> Answer {
    let parts = seen.parts();
    let parts: Vec<_> = parts.iter().map(String::as_str).collect();
    match (seen.method.as_str(), parts.as_slice()) {
        ("GET", ["collections"]) => {
            let names: Vec<_> = tables.keys().map(|name| json!({ "name": name })).collect();
            return good(json!({ "collections": names }));
        }
        ("GET", ["collections", name, "exists"]) => {
            return good(json!({ "exists": tables.contains_key(*name) }));
        }
        ("PUT", ["collections", name]) => {
            if tables.contains_key(*name) {
                return bad(409, "Wrong input: Collection already exists!");
            }
            tables.insert((*name).to_owned(), Table::new(&seen.body));
            return good(json!(true));
        }
        ("DELETE", ["collections", name]) => return good(json!(tables.remove(*name).is_some())),
        _ => {}
    }
    let Some(table) = parts.get(1).and_then(|name| tables.get_mut(*name)) else {
        return bad(404, "Not found: Collection doesn't exist!");
    };
    match (seen.method.as_str(), &parts[2..]) {
        ("GET", []) => good(table.info.clone()),
        ("PUT", ["index"]) => {
            let name = seen.body["field_name"].as_str().unwrap();
            table.info["payload_schema"][name] =
                json!({ "data_type": seen.body["field_schema"], "points": 0 });
            done()
        }
        ("PUT", ["points"]) => {
            let points = seen.body["points"].as_array().unwrap();
            assert!(points.len() <= 256, "a batch of {}", points.len());
            for point in points {
                table.put(point);
            }
            done()
        }
        ("POST", ["points"]) => {
            let ids = seen.body["ids"].as_array().unwrap();
            let wanted: Vec<_> = ids.iter().map(Id::read).collect();
            let found = table.points.iter().filter(|(id, _)| wanted.contains(id));
            good(
                found
                    .map(|(id, point)| show(id, point, &seen.body))
                    .collect(),
            )
        }
        ("POST", ["points", "delete"]) => {
            for id in seen.body["points"].as_array().unwrap() {
                table.points.remove(&Id::read(id));
            }
            done()
        }
        ("POST", ["points", "scroll"]) => good(table.scroll(&seen.body)),
        ("POST", ["points", "query"]) => good(table.query(&seen.body)),
        other => panic!("the server does not know {other:?}"),
    }
}

fn show(id: &Id, point: &Point, request: &Value) -> Value {
    let mut shown = json!({ "id": id.json(), "payload": point.payload });
    if request["with_vector"] == true {
        shown["vector"] = point.vectors.clone().into();
    }
    shown
}

fn numbers(vector: &Value) -> Vec<f64> {
    vector
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_f64().unwrap())
        .collect()
}

impl Table {
    fn settings(&self, vector: &str) -> &Value {
        &self.info["config"]["params"]["vectors"][vector]
    }

    fn put(&mut self, point: &Value) {
        let mut vectors = Map::new();
        for (name, vector) in point["vector"].as_object().unwrap() {
            let settings = self.settings(name);
            let mut vector = numbers(vector);
            assert_eq!(
                settings["size"],
                vector.len(),
                "the server refuses this vector"
            );
            if settings["distance"] == "Cosine" {
                let length = vector.iter().map(|x| x * x).sum::<f64>().sqrt();
                for x in &mut vector {
                    *x /= length;
                }
            }
            // The server keeps 32 bit floats.
            #[expect(clippy::cast_possible_truncation, reason = "as on the server")]
            let vector: Vec<_> = vector.into_iter().map(|x| x as f32).collect();
            vectors.insert(name.clone(), json!(vector));
        }
        let payload = point["payload"].clone();
        self.points
            .insert(Id::read(&point["id"]), Point { payload, vectors });
    }

    fn scroll(&self, request: &Value) -> Value {
        let limit = usize::try_from(request["limit"].as_u64().unwrap()).unwrap();
        let start = request.get("offset").map(Id::read);
        let mut points = self.points.iter().filter(|(id, point)| {
            start.as_ref().is_none_or(|start| *id >= start)
                && request
                    .get("filter")
                    .is_none_or(|filter| fits(filter, id, &point.payload))
        });
        let page: Vec<_> = points
            .by_ref()
            .take(limit)
            .map(|(id, point)| show(id, point, request))
            .collect();
        json!({ "points": page, "next_page_offset": points.next().map(|(id, _)| id.json()) })
    }

    fn query(&self, request: &Value) -> Value {
        let (name, query) = (
            request["using"].as_str().unwrap(),
            numbers(&request["query"]),
        );
        let distance = self.settings(name)["distance"].as_str().unwrap().to_owned();
        let is_distance = matches!(distance.as_str(), "Euclid" | "Manhattan");
        let mut found: Vec<(f64, Value)> = Vec::new();
        for (id, point) in &self.points {
            let Some(vector) = point.vectors.get(name).map(numbers) else {
                continue;
            };
            if !request
                .get("filter")
                .is_none_or(|filter| fits(filter, id, &point.payload))
            {
                continue;
            }
            let score = score(&distance, &query, &vector);
            let threshold = request.get("score_threshold").and_then(Value::as_f64);
            // The server works with 32 bit floats, and a score that is only as good as the threshold is not enough.
            let is_good = threshold.is_none_or(|threshold| {
                let (score, threshold) = (small(score), small(threshold));
                if is_distance {
                    score < threshold
                } else {
                    score > threshold
                }
            });
            if is_good {
                let mut shown = show(id, point, request);
                shown["score"] = json!(small(score));
                found.push((if is_distance { score } else { -score }, shown));
            }
        }
        found.sort_by(|left, right| left.0.total_cmp(&right.0));
        let page = |name: &str| usize::try_from(request[name].as_u64().unwrap()).unwrap();
        let found = found.into_iter().skip(page("offset")).take(page("limit"));
        json!({ "points": found.map(|(_, point)| point).collect::<Vec<_>>() })
    }
}

#[expect(clippy::cast_possible_truncation, reason = "the server does it")]
fn small(number: f64) -> f32 {
    number as f32
}

fn score(distance: &str, query: &[f64], vector: &[f64]) -> f64 {
    let pairs = || query.iter().zip(vector);
    let dot = pairs().map(|(a, b)| a * b).sum::<f64>();
    match distance {
        "Dot" => dot,
        "Cosine" => dot / query.iter().map(|a| a * a).sum::<f64>().sqrt(),
        "Euclid" => pairs().map(|(a, b)| (a - b).powi(2)).sum::<f64>().sqrt(),
        "Manhattan" => pairs().map(|(a, b)| (a - b).abs()).sum(),
        other => panic!("the server does not know the distance {other}"),
    }
}

/// A filter as the documentation of the server describes it.
fn fits(filter: &Value, id: &Id, payload: &Value) -> bool {
    let list = |name: &str| -> Option<&Vec<Value>> { Some(filter.get(name)?.as_array().unwrap()) };
    let all =
        |mut list: std::slice::Iter<'_, Value>| list.all(|part: &Value| fits(part, id, payload));
    if ["must", "should", "must_not"]
        .iter()
        .any(|name| filter.get(name).is_some())
    {
        return list("must").is_none_or(|parts| all(parts.iter()))
            && list("should").is_none_or(|parts| parts.iter().any(|part| fits(part, id, payload)))
            && list("must_not")
                .is_none_or(|parts| !parts.iter().any(|part| fits(part, id, payload)));
    }
    if let Some(ids) = list("has_id") {
        return ids.iter().any(|known| Id::read(known) == *id);
    }
    if let Some(field) = filter.get("is_null") {
        let value = payload.get(field["key"].as_str().unwrap());
        return value.is_some_and(Value::is_null);
    }
    let Some(value) = payload.get(filter["key"].as_str().unwrap()) else {
        return false;
    };
    if let Some(count) = filter.get("values_count") {
        assert_eq!(*count, json!({ "gte": 0 }));
        return true;
    }
    let single = std::slice::from_ref(value);
    let mut values = value.as_array().map_or(single, Vec::as_slice).iter();
    if let Some(wanted) = filter.get("match") {
        let wanted = &wanted["value"];
        assert!(!wanted.is_f64(), "the server refuses a float here");
        return values.any(|value| value == wanted);
    }
    let range = filter["range"].as_object().unwrap();
    values.any(|value| {
        range.iter().all(|(limit, wanted)| {
            let order = match (seconds(value), seconds(wanted)) {
                (Some(value), Some(wanted)) => value.total_cmp(&wanted),
                _ => return false,
            };
            match limit.as_str() {
                "gt" => order.is_gt(),
                "gte" => order.is_ge(),
                "lt" => order.is_lt(),
                _ => order.is_le(),
            }
        })
    })
}

/// A number, or a time of the tests as a number.
fn seconds(value: &Value) -> Option<f64> {
    let Some(text) = value.as_str() else {
        return value.as_f64();
    };
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<f64>().ok();
    let (day, hour, minute) = (number(8..10)?, number(11..13)?, number(14..16)?);
    let zone = match text.get(19..)? {
        "Z" | "+00:00" => 0.0,
        zone => zone.get(..3)?.parse::<f64>().ok()?,
    };
    let month = number(0..4)? * 12.0 + number(5..7)?;
    Some(((month * 31.0 + day) * 24.0 + hour - zone) * 60.0 + minute)
}
