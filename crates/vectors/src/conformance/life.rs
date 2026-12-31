//! Collections come and go.

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use serde_json::json;

use super::stage::{Failure, Item, Stage, items, wrong};
use crate::collection::{Collection, GetOptions, List, Search, UpsertOptions};

pub(super) async fn life_cycle(stage: &Stage<'_>) -> Result<(), Failure> {
    let collection: Collection<Item> = stage.open(stage.item_definition(|field| field)?)?;
    let name = collection.name().to_owned();
    let no_options = JsonMap::new();
    let (all, name, options) = (stage.store, name.as_str(), &no_options);
    let collection = &collection;
    let is_there = |what: &'static str, expected: bool| async move {
        stage.same(what, expected, || collection.exists()).await?;
        let listed = || async move {
            let names = all.list_collections(options).await?;
            Ok(names.iter().any(|known| known == name))
        };
        stage
            .same("the collection is in the list", expected, listed)
            .await?;
        let asked = || all.collection_exists(name, options);
        stage
            .same("the store knows the collection", expected, asked)
            .await
    };
    is_there("a new name exists", false).await?;
    collection.ensure_exists().await?;
    is_there("a collection exists after ensure_exists", true).await?;
    stage.write(collection, &items()).await?;
    collection.ensure_exists().await?;
    let count = || async move { Ok(collection.list(List::new()).await?.len()) };
    stage
        .same("the records after a second ensure_exists", 5, count)
        .await?;
    collection.ensure_deleted().await?;
    is_there("a collection exists after ensure_deleted", false).await?;
    collection.ensure_deleted().await?;

    collection.ensure_exists().await?;
    stage
        .same("the records of a collection that was made again", 0, count)
        .await?;
    all.delete_collection(name, options).await?;
    is_there("a collection exists after delete_collection", false).await?;
    all.delete_collection(name, options).await?;
    Ok(())
}

/// An option that the store does not know is a mistake of the program. To ignore it would hide the mistake.
pub(super) async fn unknown_options(stage: &Stage<'_>) -> Result<(), Failure> {
    const NAME: &str = "conformance_unknown_option";
    let collection = stage.with_items(&items()).await?;
    let options = JsonMap::from_iter([(NAME.to_owned(), json!(1))]);
    let raw = collection.raw();
    let refused = |operation: &str, result: Result<()>| match result.map_err(|error| error.kind()) {
        Err(ErrorKind::InvalidValue | ErrorKind::Unsupported) => Ok(()),
        Err(kind) => wrong(format!("{operation} gives {kind:?} for an unknown option.")),
        Ok(()) => wrong(format!("{operation} ignores an unknown option.")),
    };
    let upsert = UpsertOptions::keep_vectors().provider_option(NAME, 1);
    refused(
        "upsert",
        collection.upsert_with(&items(), &upsert).await.map(drop),
    )?;
    let get = GetOptions::new().provider_option(NAME, 1);
    refused("get", collection.get_with(["a"], &get).await.map(drop))?;
    let list = List::new().provider_option(NAME, 1);
    refused("list", collection.list(list).await.map(drop))?;
    refused("delete", collection.delete_with(["a"], &options).await)?;
    let search = Search::vector([1.0_f32, 0.0, 0.0]).provider_option(NAME, 1);
    let found: Result<_, Error> = async { collection.search(search).await?.collect().await }.await;
    refused("search", found.map(drop))?;
    refused("exists", raw.exists(&options).await.map(drop))?;
    refused("ensure_exists", raw.ensure_exists(&options).await)?;
    refused("ensure_deleted", raw.ensure_deleted(&options).await)?;
    refused(
        "list_collections",
        stage.store.list_collections(&options).await.map(drop),
    )
}
