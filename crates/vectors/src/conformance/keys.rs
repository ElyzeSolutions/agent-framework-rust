//! Kinds of keys.

use agent_framework_types::Result;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::hostile::HOSTILE_TEXTS;
use super::stage::{Failure, Item, Stage, items, wrong};
use crate::collection::{Collection, List};
use crate::definition::{Field, FieldType};
use crate::filter::{Filter, FilterValue};
use crate::key::Key;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Keyed<K> {
    id: K,
    text: String,
    #[serde(default)]
    vector: Option<Vec<f32>>,
}

impl<K> Keyed<K> {
    fn new(id: K, text: &str) -> Self {
        Self {
            id,
            text: text.to_owned(),
            vector: Some(vec![1.0, 0.0, 0.0]),
        }
    }
}

fn fields(key: Field) -> [Field; 3] {
    let text = Field::data("text", FieldType::Text).indexed();
    [key, text, Field::vector("vector", 3)]
}

async fn one_kind<K>(stage: &Stage<'_>, ty: FieldType, keys: [K; 2]) -> Result<(), Failure>
where
    K: Clone + Into<Key> + Serialize + for<'de> Deserialize<'de> + Send + Sync + 'static,
{
    if stage
        .capabilities()?
        .key_types
        .is_none_or(|types| !types.contains(&ty))
    {
        return Err(Failure::NotThere(format!(
            "The store has no keys of the type '{ty}'."
        )));
    }
    let definition = stage.definition(fields(Field::key("id", ty)))?;
    let collection: Collection<Keyed<K>> = stage.open(definition)?;
    collection.ensure_exists().await?;
    let keys = keys.map(Into::<Key>::into);
    let records = [
        Keyed::new(read(&keys[0])?, "one"),
        Keyed::new(read(&keys[1])?, "two"),
    ];
    let written = stage.write(&collection, &records).await?;
    if written != keys {
        return wrong(format!("The written keys are {written:?}, not {keys:?}."));
    }
    let (collection, second) = (&collection, &keys[1]);
    let texts = |records: Vec<Keyed<K>>| records.into_iter().map(|record| record.text).collect();
    let expected: Vec<String> = vec!["two".to_owned()];
    let ask = || async move { Ok(texts(collection.get([second]).await?)) };
    stage
        .same("the record of the second key", expected.clone(), ask)
        .await?;
    let ask = || async move {
        let filter = Filter::is_in("id", [second].into_iter().collect::<FilterValue>());
        Ok(texts(collection.list(List::new().filter(filter)).await?))
    };
    stage
        .same("the record of a filter on the key", expected, ask)
        .await?;
    collection.delete([second]).await?;
    let ask = || async move { Ok(texts(collection.list(List::new()).await?)) };
    stage
        .same("the record that stays", vec!["one".to_owned()], ask)
        .await
}

fn read<K: for<'de> Deserialize<'de>>(key: &Key) -> Result<K> {
    Ok(serde_json::from_value(key.to_json())?)
}

pub(super) async fn integer_keys(stage: &Stage<'_>) -> Result<(), Failure> {
    one_kind(stage, FieldType::Integer, [7_i64, 9_007_199_254_740_993]).await
}

pub(super) async fn uuid_keys(stage: &Stage<'_>) -> Result<(), Failure> {
    one_kind(stage, FieldType::Uuid, [Uuid::new_v4(), Uuid::new_v4()]).await
}

pub(super) async fn auto_keys(stage: &Stage<'_>) -> Result<(), Failure> {
    let types = stage.capabilities()?.auto_key_types;
    if types.is_empty() {
        return Err(Failure::NotThere("The store makes no keys.".to_owned()));
    }
    for ty in types {
        let key = Field::key("id", ty).auto_generated();
        let collection: Collection<Keyed<Option<serde_json::Value>>> =
            stage.open(stage.definition(fields(key))?)?;
        collection.ensure_exists().await?;
        let records = [Keyed::new(None, "one"), Keyed::new(None, "two")];
        let keys = stage.write(&collection, &records).await?;
        if keys.first() == keys.get(1) {
            return wrong("The store made the same key two times.");
        }
        let (collection, keys) = (&collection, &keys);
        let ask = || async move {
            let records = collection.get(keys).await?;
            Ok(records
                .into_iter()
                .map(|record| record.text)
                .collect::<Vec<_>>())
        };
        let expected = vec!["one".to_owned(), "two".to_owned()];
        stage
            .same("the records with the new keys", expected, ask)
            .await?;
    }
    Ok(())
}

/// A key is a value too: it must not change what a read or a delete does.
pub(super) async fn hostile_keys(stage: &Stage<'_>) -> Result<(), Failure> {
    let collection = &stage.with_items(&items()).await?;
    for text in HOSTILE_TEXTS {
        let item = Item::new(text, "Hostile", 7, [0.0, 0.0, 1.0]);
        // A database can have rules for the letters of a key. Then it says no, and nothing happens.
        match stage.write(collection, std::slice::from_ref(&item)).await {
            Ok(_) => {}
            Err(Failure::Wrong(text)) if text.starts_with("InvalidValue") => {
                continue;
            }
            Err(failure) => return Err(failure),
        }
        let ask = || async move {
            let records = collection.get([*text]).await?;
            Ok(records.into_iter().map(|item| item.id).collect::<Vec<_>>())
        };
        stage
            .same("the record of a hostile key", vec![item.id.clone()], ask)
            .await?;
        collection.delete([*text]).await?;
        let count = || async move { Ok(collection.list(List::new()).await?.len()) };
        stage
            .same(&format!("the records after a delete of {text:?}"), 5, count)
            .await?;
    }
    Ok(())
}
