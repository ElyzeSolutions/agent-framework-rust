//! Databases and containers: what is there, what is made and what goes away.

use http::{HeaderMap, Method};
use serde_json::{Value, json};

use super::connection::{Connection, Reply};
use super::path::name;
use super::patience::{Patience, Repeat};
use crate::{ContainerSpec, CosmosError, CosmosErrorKind};

const NEXT: &str = "x-ms-continuation";

/// Sends a request until it works. Each of these requests can be repeated: a second creation finds the first one.
async fn send(
    connection: &Connection,
    method: Method,
    path: &str,
    headers: &HeaderMap,
    body: &Value,
) -> Result<Reply, CosmosError> {
    let body = if body.is_null() {
        Vec::new()
    } else {
        body.to_string().into_bytes()
    };
    let mut patience = Patience::new(Repeat::Always);
    loop {
        let answer = connection.send(
            method.clone(),
            path.to_owned(),
            headers.clone(),
            body.clone(),
        );
        match answer.await {
            Ok(reply) => return Ok(reply),
            Err(error) => patience.after(error).await?,
        }
    }
}

/// Reads the description of a resource.
pub(super) async fn read(connection: &Connection, path: &str) -> Result<Reply, CosmosError> {
    send(
        connection,
        Method::GET,
        path,
        &HeaderMap::new(),
        &Value::Null,
    )
    .await
}

/// The names of all containers of a database.
pub(super) async fn containers(
    connection: &Connection,
    database: &str,
) -> Result<Vec<String>, CosmosError> {
    let path = format!("dbs/{}/colls", name("database", database)?);
    let mut headers = HeaderMap::new();
    let mut names = Vec::new();
    loop {
        let mut reply = send(connection, Method::GET, &path, &headers, &Value::Null).await?;
        let page = reply.body.get("DocumentCollections");
        let Some(page) = page.and_then(Value::as_array) else {
            let text = "The answer of Azure Cosmos DB has no list of containers.";
            return Err(CosmosError::new(CosmosErrorKind::Other, text));
        };
        let ids = page.iter().filter_map(|container| container.get("id"));
        names.extend(ids.filter_map(|id| Some(id.as_str()?.to_owned())));
        let Some(next) = reply.headers.remove(NEXT) else {
            return Ok(names);
        };
        headers.insert(NEXT, next);
    }
}

/// Deletes a container. After an unclear answer it asks again, so the error can be "not found" when the first request worked.
pub(super) async fn delete_container(
    connection: &Connection,
    database: &str,
    container: &str,
) -> Result<(), CosmosError> {
    let database = name("database", database)?;
    let path = format!("dbs/{database}/colls/{}", name("container", container)?);
    let headers = HeaderMap::new();
    let answer = send(connection, Method::DELETE, &path, &headers, &Value::Null).await;
    // A new container with this name starts to count its writes at the beginning.
    connection.forget_tokens(&path);
    answer.map(drop)
}

/// Reads first: a program often may read a description, but not create anything.
async fn read_or_create(
    connection: &Connection,
    parent: &str,
    id: &str,
    body: &Value,
) -> Result<Reply, CosmosError> {
    let own = format!("{parent}/{id}");
    match read(connection, &own).await {
        Err(error) if error.kind() == CosmosErrorKind::NotFound => connection.forget_tokens(&own),
        answer => return answer,
    }
    match send(connection, Method::POST, parent, &HeaderMap::new(), body).await {
        // Somebody else was faster.
        Err(error) if error.kind() == CosmosErrorKind::Conflict => read(connection, &own).await,
        answer => answer,
    }
}

pub(super) async fn database(connection: &Connection, id: &str) -> Result<(), CosmosError> {
    let path = name("database", id)?;
    read_or_create(connection, "dbs", &path, &json!({ "id": id })).await?;
    Ok(())
}

pub(super) async fn container(
    connection: &Connection,
    database: &str,
    spec: &ContainerSpec,
) -> Result<(), CosmosError> {
    let parent = format!("dbs/{}/colls", name("database", database)?);
    let path = name("container", &spec.name)?;
    let mut body = spec.properties.clone();
    let kind = if spec.partition_key.len() > 1 {
        "MultiHash"
    } else {
        "Hash"
    };
    let key = json!({ "paths": spec.partition_key, "kind": kind, "version": 2 });
    body.insert("id".into(), spec.name.as_str().into());
    body.insert("partitionKey".into(), key);
    if let Some(seconds) = spec.default_ttl {
        body.insert("defaultTtl".into(), seconds.into());
    }
    let reply = read_or_create(connection, &parent, &path, &body.into()).await?;
    let paths = reply.body.pointer("/partitionKey/paths");
    if paths.is_some_and(|paths| *paths != json!(spec.partition_key)) {
        let text = format!(
            "The container '{}' exists with another partition key. This store needs {}.",
            spec.name,
            spec.partition_key.join(", ")
        );
        return Err(CosmosError::new(CosmosErrorKind::Invalid, text));
    }
    if spec.default_ttl.is_some() && reply.body.get("defaultTtl").is_none_or(Value::is_null) {
        tracing::warn!(
            container = %spec.name,
            "The container has no time to live. Azure Cosmos DB ignores the time to live of its documents."
        );
    }
    Ok(())
}
