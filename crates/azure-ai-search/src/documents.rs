//! Records as documents, and the batches that write them.

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::{StoredRecord, partly_written};
use agent_framework_vectors::{Definition, Key, Vector};
use http::Method;
use serde_json::{Value, json};

use agent_framework_vectors::store::http::Call;

use crate::connection::{SearchConnection, invalid};
use crate::field::Number;
use crate::index::Schema;

/// The most documents of one request.
const MAX_ACTIONS: usize = 1000;
/// The most bytes of one request.
const MAX_BYTES: usize = 16 * 1024 * 1024;
/// `{"value":[]}`
const ENVELOPE: usize = 12;
const ACTION: &str = "@search.action";

/// The rules of the service for a key. With them a key is safe in a filter too.
pub(crate) fn check_key(key: &Key) -> Result<&str> {
    let fits = |letter: u8| letter.is_ascii_alphanumeric() || matches!(letter, b'_' | b'=' | b'-');
    match key {
        Key::Text(key)
            if (1..=1024).contains(&key.len())
                && !key.starts_with('_')
                && key.bytes().all(fits) =>
        {
            Ok(key)
        }
        _ => Err(Error::new(
            ErrorKind::InvalidValue,
            "Azure AI Search keys must contain 1-1024 ASCII letters, digits, '-', '_', or '=', and cannot start with '_'.",
        )),
    }
}

/// Checks each number and gives the list for the service.
pub(crate) fn encode_vector(vector: &Vector, number: Number) -> Result<Value> {
    let Some(numbers) = vector.to_f64() else {
        return Err(Error::new(
            ErrorKind::InvalidType,
            "Azure AI Search vectors must be dense numeric sequences, not source text, binary or sparse data.",
        ));
    };
    let (smallest, biggest, is_whole) = number.range();
    // A number that is not a number is in no range.
    if !numbers
        .iter()
        .all(|value| (smallest..=biggest).contains(value))
    {
        return Err(Error::new(
            ErrorKind::InvalidValue,
            format!(
                "Azure AI Search vector values must be finite and within [{smallest}, {biggest}]."
            ),
        ));
    }
    if !is_whole {
        return Ok(vector.to_json());
    }
    if numbers.iter().any(|value| value.fract() != 0.0) {
        return Err(Error::new(
            ErrorKind::InvalidType,
            "This Azure AI Search vector field takes only whole numbers.",
        ));
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the numbers are whole and in the range of a small integer"
    )]
    let whole = numbers.iter().map(|value| *value as i64);
    Ok(whole.collect())
}

/// The document of a record.
fn encode(record: StoredRecord, schema: &Schema) -> Result<Value> {
    let mut document = record.values;
    for field in &schema.fields {
        let Some(number) = field.number else {
            continue;
        };
        let vector = record.vectors.get(&field.name);
        let vector = vector.map(|vector| encode_vector(vector, number));
        document.insert(field.name.clone(), vector.transpose()?.unwrap_or_default());
    }
    Ok(document.into())
}

/// The record of a document, without what the service adds.
pub(crate) fn decode(mut document: JsonMap, definition: &Definition) -> Result<StoredRecord> {
    let mut record = StoredRecord::default();
    for (field, settings) in definition.vectors() {
        let name = field.storage_name();
        let vector = document.remove(name).unwrap_or_default();
        let vector = Vector::from_json(vector, &settings.element)
            .map_err(|error| invalid(&format!("has a wrong vector '{name}'")).with_source(error))?;
        if let Some(vector) = vector {
            record.vectors.insert(name.to_owned(), vector);
        }
    }
    document.retain(|name, _| !name.starts_with('@'));
    record.values = document;
    Ok(record)
}

/// Counts what a value needs as JSON, without a copy of it.
fn length(value: &Value) -> Result<usize> {
    struct Counter(usize);
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter(0);
    serde_json::to_writer(&mut counter, value)?;
    Ok(counter.0)
}

/// Some documents of one request, with the keys that the answer must have.
struct Batch {
    documents: Vec<Value>,
    keys: Vec<String>,
}

/// Splits the documents into requests that the service takes.
fn split(documents: Vec<(String, Value)>) -> Result<Vec<Batch>> {
    let mut batches: Vec<Batch> = Vec::new();
    let mut size = 0;
    for (position, (key, document)) in documents.into_iter().enumerate() {
        let length = length(&document)?;
        if length + ENVELOPE > MAX_BYTES {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                format!(
                    "Azure AI Search document at position {position} exceeds the 16 MiB indexing limit."
                ),
            ));
        }
        match batches.last_mut() {
            // A comma stands before each document but the first.
            Some(batch) if batch.keys.len() < MAX_ACTIONS && size + 1 + length <= MAX_BYTES => {
                batch.documents.push(document);
                batch.keys.push(key);
                size += 1 + length;
            }
            _ => {
                batches.push(Batch {
                    documents: vec![document],
                    keys: vec![key],
                });
                size = ENVELOPE + length;
            }
        }
    }
    Ok(batches)
}

/// The answer has one result for each document, in any order.
fn check_results(answer: &Value, mut expected: Vec<String>) -> Result<()> {
    let results = answer.get("value").and_then(Value::as_array);
    let results = results.ok_or_else(|| invalid("has no indexing results"))?;
    let keys = results
        .iter()
        .map(|result| Some(result.get("key")?.as_str()?.to_owned()));
    let mut keys: Vec<_> = keys.collect::<Option<_>>().unwrap_or_default();
    keys.sort_unstable();
    expected.sort_unstable();
    if keys != expected {
        return Err(invalid("has an unexpected set of indexing results").into());
    }
    let failed = results
        .iter()
        .filter(|result| result.get("status") != Some(&Value::Bool(true)));
    // The text of the service can repeat the document, so only the codes are in the message.
    let codes: Vec<_> = failed
        .map(|result| result.get("statusCode").unwrap_or(&Value::Null).to_string())
        .collect();
    if codes.is_empty() {
        return Ok(());
    }
    Err(Error::new(
        ErrorKind::Integration,
        format!(
            "Azure AI Search partially failed {}/{} indexing actions (status codes: {}). The batch is not atomic; retry with the same application keys.",
            codes.len(),
            results.len(),
            codes.join(", ")
        ),
    ))
}

async fn send(
    connection: &SearchConnection,
    path: &str,
    documents: Vec<(String, Value)>,
) -> Result<()> {
    let count = documents.len();
    let mut written = 0;
    for batch in split(documents)? {
        let size = batch.keys.len();
        let body = Value::Object(JsonMap::from_iter([(
            "value".to_owned(),
            Value::Array(batch.documents),
        )]));
        let call = Call::new(Method::POST, format!("{path}/docs/search.index")).body(body);
        let answer = connection.send(call).await.map_err(Error::from);
        answer
            .and_then(|answer| check_results(&answer.body, batch.keys))
            .map_err(|error| partly_written(error, written, count))?;
        written += size;
    }
    Ok(())
}

/// Writes records. A mistake in one of them writes nothing.
pub(crate) async fn upload(
    connection: &SearchConnection,
    path: &str,
    records: Vec<StoredRecord>,
    definition: &Definition,
    schema: &Schema,
) -> Result<Vec<Key>> {
    let mut keys = Vec::with_capacity(records.len());
    let mut documents = Vec::with_capacity(records.len());
    for record in records {
        let key = record.key(definition)?;
        let key = key.unwrap_or_else(|| Key::Text(String::new()));
        let name = check_key(&key)?.to_owned();
        let mut document = encode(record, schema)?;
        if let Value::Object(document) = &mut document {
            document.insert(ACTION.to_owned(), json!("upload"));
        }
        documents.push((name, document));
        keys.push(key);
    }
    send(connection, path, documents).await?;
    Ok(keys)
}

pub(crate) async fn delete(
    connection: &SearchConnection,
    path: &str,
    keys: &[Key],
    key_name: &str,
) -> Result<()> {
    let documents = keys.iter().map(|key| {
        let key = check_key(key)?;
        let document = JsonMap::from_iter([
            (ACTION.to_owned(), json!("delete")),
            (key_name.to_owned(), json!(key)),
        ]);
        Ok((key.to_owned(), document.into()))
    });
    send(connection, path, documents.collect::<Result<Vec<_>>>()?).await
}

/// Sends a search and reads all pages of its answer.
pub(crate) async fn search(
    connection: &SearchConnection,
    index: &str,
    body: JsonMap,
    top: usize,
) -> Result<Vec<JsonMap>> {
    let mut body = Value::Object(body);
    let mut found = Vec::new();
    loop {
        let path = format!("{index}/docs/search.post.search");
        let call = Call::new(Method::POST, path).body(body.clone());
        let call = connection.identify(call).await?;
        let mut answer = connection.send(call).await?.body;
        let Some(Value::Array(page)) = answer.get_mut("value").map(Value::take) else {
            return Err(invalid("has no list of documents").into());
        };
        let is_empty = page.is_empty();
        for document in page {
            let Value::Object(document) = document else {
                return Err(invalid("has a document that is not an object").into());
            };
            found.push(document);
        }
        let next = answer
            .get_mut("@search.nextPageParameters")
            .map(Value::take);
        match next {
            Some(next @ Value::Object(_)) if found.len() < top => {
                // The reader would ask for ever.
                if is_empty || next == body {
                    return Err(invalid("repeats a page").into());
                }
                body = next;
            }
            _ => break,
        }
    }
    found.truncate(top);
    Ok(found)
}
