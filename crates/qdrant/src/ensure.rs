//! Makes a collection, or checks the one that is there.

use std::time::Duration;

use agent_framework_transport::ServiceError;
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::http::{Call, CallError};
use agent_framework_vectors::{Definition, IndexKind};
use http::Method;
use serde_json::{Value, json};

use crate::client::{Client, invalid, path};
use crate::options::CreateOptions;
use crate::schema;

/// How often to ask again for a collection that somebody else makes at the same time.
const TRIES: u32 = 5;

pub(crate) async fn ensure(
    client: &Client,
    name: &str,
    definition: &Definition,
    options: CreateOptions,
) -> Result<()> {
    let mut made_by_other = false;
    if !client.exists(name).await? {
        made_by_other = create(client, name, definition, options).await?;
    }
    let info = read(client, name, made_by_other).await?;
    let config = info.get("config").unwrap_or(&Value::Null);
    schema::check_vectors(definition, config)?;
    add_indexes(client, name, definition, &info).await
}

/// True when somebody else was faster.
async fn create(
    client: &Client,
    name: &str,
    definition: &Definition,
    options: CreateOptions,
) -> Result<bool> {
    let mut vectors = JsonMap::new();
    for (field, settings) in definition.vectors() {
        let mut vector = json!({
            "size": settings.dimensions,
            "distance": schema::distance(&settings.metric)?,
        });
        if let (IndexKind::Flat, Some(vector)) = (&settings.index, vector.as_object_mut()) {
            vector.insert("hnsw_config".to_owned(), json!({ "m": 0 }));
        }
        vectors.insert(field.storage_name().to_owned(), vector);
    }
    let body = JsonMap::from_iter([("vectors".to_owned(), Value::Object(vectors))]);
    let call = options.apply(body, Call::new(Method::PUT, path(name)));
    match client.send(call).await {
        Ok(Value::Bool(true)) => Ok(false),
        Ok(_) if client.exists(name).await? => Ok(false),
        Ok(_) => {
            let text = format!("Qdrant did not create collection '{name}'.");
            Err(Error::new(ErrorKind::Integration, text))
        }
        Err(error) if error.status() == Some(409) => Ok(true),
        Err(error) => Err(error.into()),
    }
}

/// The description of the collection. The server says that a collection exists before its parts are ready, and only then a wait helps.
async fn read(client: &Client, name: &str, made_by_other: bool) -> Result<Value> {
    let is_not_ready = |error: &CallError| {
        let answer = std::error::Error::source(error);
        let answer = answer.and_then(|cause| cause.downcast_ref::<ServiceError>());
        let text = b"0 of 0 read operations failed";
        error.status() == Some(500)
            && answer.is_some_and(|answer| {
                let mut parts = answer.body.windows(text.len());
                parts.any(|part| part == text)
            })
    };
    let mut tries = 0;
    loop {
        match client.send(Call::new(Method::GET, path(name))).await {
            Ok(info) => return Ok(info),
            Err(error) if made_by_other && tries < TRIES && is_not_ready(&error) => {
                tokio::time::sleep(Duration::from_millis(50 << tries)).await;
                tries += 1;
            }
            Err(error) => return Err(error.into()),
        }
    }
}

async fn add_indexes(
    client: &Client,
    name: &str,
    definition: &Definition,
    info: &Value,
) -> Result<()> {
    for field in definition.data() {
        let Some(index) = schema::payload_index(field)? else {
            continue;
        };
        let field = field.storage_name();
        let known = info
            .get("payload_schema")
            .and_then(|known| known.get(field));
        if let Some(known) = known {
            if known.get("data_type").and_then(Value::as_str) != Some(index) {
                let text = format!("Existing Qdrant payload index '{field}' has a different type.");
                return Err(Error::new(ErrorKind::InvalidValue, text));
            }
            continue;
        }
        let call = Call::new(Method::PUT, format!("{}/index", path(name)))
            .query("wait", true)
            .body(json!({ "field_name": field, "field_schema": index }));
        check_written(&client.send(call).await?)?;
    }
    Ok(())
}

/// The server can answer before the work is done. Then nobody knows if it works.
pub(crate) fn check_written(result: &Value) -> Result<(), CallError> {
    match result.get("status").and_then(Value::as_str) {
        Some("completed") => Ok(()),
        status => Err(invalid(&format!(
            "says that the write did not complete: {}",
            status.unwrap_or("no status")
        ))),
    }
}
