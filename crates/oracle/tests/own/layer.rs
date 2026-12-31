//! The suite of the stores has a list, a time and an empty text in its records, and Oracle has none of them. This layer keeps the list as a
//! text, the time as a number and the empty text as a sign, so that the suite can test all the rest.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::time::{read_date_time, write_date_time};
use agent_framework_vectors::store::{
    Capabilities, Condition, ListRequest, RawCollection, RawSearch, SearchResult, SearchResults,
    StoredRecord, Test, VectorStore,
};
use agent_framework_vectors::{Definition, Field, FieldType, Key};
use serde_json::{Value, json};

/// It comes before each other text, like the empty one.
const EMPTY: &str = "\u{1}";

fn is_list(field: &Field) -> bool {
    matches!(field.ty(), Some(FieldType::List(_)))
}

fn is_time(field: &Field) -> bool {
    field.ty() == Some(&FieldType::DateTime)
}

/// The field in a form that Oracle has. The store makes no indexes for data.
fn field_there(field: &Field) -> Field {
    let ty = match field.ty() {
        Some(ty) if !field.is_key() => ty,
        _ => return field.clone(),
    };
    let ty = match ty {
        FieldType::List(_) => FieldType::Text,
        FieldType::DateTime => FieldType::Integer,
        ty => ty.clone(),
    };
    Field::data(field.name(), ty).stored_as(field.storage_name())
}

fn there(field: &Field, value: &mut Value) {
    if is_list(field) && !value.is_null() {
        *value = json!(value.to_string());
    } else if is_time(field)
        && let Value::String(text) = value
    {
        *value = json!(read_date_time(text).unwrap());
    } else if *value == "" {
        *value = json!(EMPTY);
    }
}

fn back(definition: &Definition, mut record: StoredRecord) -> StoredRecord {
    for field in definition.fields() {
        let Some(value) = record.values.get_mut(field.storage_name()) else {
            continue;
        };
        if let Value::String(text) = value
            && is_list(field)
        {
            *value = serde_json::from_str(text).unwrap();
        } else if let Some(time) = value.as_i64().filter(|_| is_time(field)) {
            *value = json!(write_date_time(time).unwrap());
        } else if *value == EMPTY {
            *value = json!("");
        }
    }
    record
}

fn change(condition: &mut Condition) -> Result<()> {
    let condition = match condition {
        Condition::And(parts) | Condition::Or(parts) => {
            return parts.iter_mut().try_for_each(change);
        }
        Condition::Not(part) => return change(part),
        Condition::Field(condition) => condition,
    };
    let Some(field) = &mut condition.field else {
        return Ok(());
    };
    if is_list(field) {
        let text = "Oracle has no lists.";
        return Err(Error::new(ErrorKind::Unsupported, text));
    }
    match &mut condition.test {
        Test::Eq(value)
        | Test::Ne(value)
        | Test::Gt(value)
        | Test::Gte(value)
        | Test::Lt(value)
        | Test::Lte(value) => there(field, value),
        Test::Between(from, to) => [from, to].into_iter().for_each(|value| there(field, value)),
        Test::In(values) | Test::NotIn(values) => {
            for value in values {
                there(field, value);
            }
        }
        _ => {}
    }
    *field = field_there(field);
    Ok(())
}

pub struct Layer<S>(pub S);

impl<S: VectorStore> VectorStore for Layer<S> {
    fn collection(&self, name: &str, asked: Arc<Definition>) -> Result<Arc<dyn RawCollection>> {
        let fields = Definition::new(asked.fields().iter().map(field_there))?;
        let raw = self.0.collection(name, Arc::new(fields))?;
        Ok(Arc::new(Changed { raw, asked }))
    }

    fn list_collections<'a>(&'a self, options: &'a JsonMap) -> BoxFuture<'a, Result<Vec<String>>> {
        self.0.list_collections(options)
    }

    fn collection_exists<'a>(
        &'a self,
        name: &'a str,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<bool>> {
        self.0.collection_exists(name, options)
    }

    fn delete_collection<'a>(
        &'a self,
        name: &'a str,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>> {
        self.0.delete_collection(name, options)
    }
}

struct Changed {
    raw: Arc<dyn RawCollection>,
    asked: Arc<Definition>,
}

impl RawCollection for Changed {
    fn name(&self) -> &str {
        self.raw.name()
    }

    fn definition(&self) -> &Arc<Definition> {
        &self.asked
    }

    fn capabilities(&self) -> &Capabilities {
        self.raw.capabilities()
    }

    fn exists<'a>(&'a self, options: &'a JsonMap) -> BoxFuture<'a, Result<bool>> {
        self.raw.exists(options)
    }

    fn ensure_exists<'a>(&'a self, options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        self.raw.ensure_exists(options)
    }

    fn ensure_deleted<'a>(&'a self, options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        self.raw.ensure_deleted(options)
    }

    fn upsert<'a>(
        &'a self,
        mut records: Vec<StoredRecord>,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<Key>>> {
        for record in &mut records {
            for field in self.asked.fields().iter().filter(|field| !field.is_key()) {
                if let Some(value) = record.values.get_mut(field.storage_name()) {
                    there(field, value);
                }
            }
        }
        self.raw.upsert(records, options)
    }

    fn get<'a>(
        &'a self,
        keys: &'a [Key],
        include_vectors: bool,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>> {
        Box::pin(async move {
            let records = self.raw.get(keys, include_vectors, options).await?;
            let records = records.into_iter().map(|record| back(&self.asked, record));
            Ok(records.collect())
        })
    }

    fn list<'a>(
        &'a self,
        mut request: ListRequest,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>> {
        Box::pin(async move {
            request.filter.as_mut().map_or(Ok(()), change)?;
            for order in &mut request.order_by {
                order.0 = field_there(&order.0);
            }
            let records = self.raw.list(request, options).await?;
            let records = records.into_iter().map(|record| back(&self.asked, record));
            Ok(records.collect())
        })
    }

    fn delete<'a>(&'a self, keys: &'a [Key], options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        self.raw.delete(keys, options)
    }

    fn search<'a>(
        &'a self,
        mut request: RawSearch,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<SearchResults<StoredRecord>>> {
        Box::pin(async move {
            request.filter.as_mut().map_or(Ok(()), change)?;
            let found = self.raw.search(request, options).await?;
            let metadata = found.metadata.clone();
            let found = found.collect().await?.into_iter();
            let found =
                found.map(|one| SearchResult::new(back(&self.asked, one.record), one.score));
            Ok(SearchResults::new(found.collect()).with_metadata(metadata))
        })
    }
}
