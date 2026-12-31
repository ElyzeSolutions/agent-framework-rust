//! Writes and deletes records.

use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::Key;
use agent_framework_vectors::store::StoredRecord;
use serde_json::Value;

use super::SqlCollection;
use crate::database::Transaction;
use crate::decode::json_of;
use crate::dialect::Slot;
use crate::encode::{encode, encode_vector};
use crate::statement::{Statement, Writer};
use crate::table::Table;
use crate::value::{Row, SqlValue};

/// Records on their way to the table.
#[derive(Default)]
struct Rows {
    /// The places of the records in the call.
    places: Vec<usize>,
    values: Vec<Row>,
}

impl SqlCollection {
    /// Writes all records in one transaction, so a failure writes none of them.
    pub(super) async fn write(&self, records: Vec<StoredRecord>) -> Result<Vec<Key>> {
        self.client.check_open()?;
        if records.is_empty() {
            return Ok(Vec::new());
        }
        let mut keys: Vec<Option<Key>> = Vec::with_capacity(records.len());
        let (mut keyed, mut without_key) = (Rows::default(), Rows::default());
        // All records first: a mistake in one of them must write nothing.
        for (place, mut record) in records.into_iter().enumerate() {
            let key = self.key_of(&record)?;
            let rows = match &key {
                Some(key) => {
                    record.set_key(key, &self.table.definition);
                    &mut keyed
                }
                None => &mut without_key,
            };
            rows.places.push(place);
            rows.values.push(self.row(record, key.is_some())?);
            keys.push(key);
        }
        self.check_width()?;
        // Two callers that write the same records in another order would wait for each other forever.
        let mut order: Vec<_> = keyed.places.into_iter().zip(keyed.values).collect();
        order.sort_by(|(one, _), (other, _)| keys.get(*one).cmp(&keys.get(*other)));
        (keyed.places, keyed.values) = order.into_iter().unzip();
        let mut transaction = self.client.begin().await?;
        let result = self
            .write_rows(transaction.as_mut(), keyed, without_key, &mut keys)
            .await;
        self.client.finish(transaction, result).await?;
        let keys: Option<Vec<_>> = keys.into_iter().collect();
        keys.ok_or_else(|| self.dialect.missing_key(&self.table, false))
    }

    fn key_of(&self, record: &StoredRecord) -> Result<Option<Key>> {
        let definition = &self.table.definition;
        let field = definition.key();
        if let Some(key) = record.key(definition)? {
            return Ok(Some(key));
        }
        if !field.is_auto_generated() {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                format!("Record is missing vector store field '{}'.", field.name()),
            ));
        }
        Ok(self.dialect.make_key(definition.key_type()))
    }

    /// The values in the order of the columns.
    fn row(&self, mut record: StoredRecord, with_key: bool) -> Result<Row> {
        let dialect = self.dialect.as_ref();
        let columns = self.table.columns.iter();
        let columns = columns.filter(|column| with_key || !column.field.is_key());
        columns
            .map(|column| {
                let field = &column.field;
                let name = field.storage_name();
                if field.as_vector().is_some() {
                    return encode_vector(dialect, field, record.vectors.remove(name));
                }
                let value = record.values.remove(name).ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidValue,
                        format!("Record is missing vector store field '{}'.", field.name()),
                    )
                })?;
                encode(dialect, field, &value)
            })
            .collect()
    }

    fn check_width(&self) -> Result<()> {
        let most = self.dialect.max_parameters();
        if self.table.columns.len() <= most {
            return Ok(());
        }
        Err(Error::new(
            ErrorKind::InvalidValue,
            format!(
                "{} queries support at most {most} bound parameters.",
                self.dialect.name()
            ),
        ))
    }

    /// Records with a key come first. So a new key of the database can collide with one of them, which is an error, but can never be
    /// overwritten by one.
    async fn write_rows(
        &self,
        transaction: &mut dyn Transaction,
        keyed: Rows,
        without_key: Rows,
        keys: &mut [Option<Key>],
    ) -> Result<()> {
        if !keyed.values.is_empty() {
            let upsert = self.dialect.upsert(&self.table);
            let count = keyed.values.len();
            let answers = transaction.query_many(&upsert.text, keyed.values).await?;
            if upsert.returns_key {
                self.new_keys(answers, count, true)?;
            }
        }
        if !without_key.values.is_empty() {
            let text = self.dialect.insert(&self.table);
            let count = without_key.values.len();
            let answers = transaction.query_many(&text, without_key.values).await?;
            let made = self.new_keys(answers, count, false)?;
            for (place, key) in without_key.places.into_iter().zip(made) {
                if let Some(slot) = keys.get_mut(place) {
                    *slot = Some(key);
                }
            }
        }
        Ok(())
    }

    /// The key that each run of the statement gave.
    fn new_keys(&self, answers: Vec<Vec<Row>>, count: usize, keyed: bool) -> Result<Vec<Key>> {
        let missing = || self.dialect.missing_key(&self.table, keyed);
        if answers.len() != count {
            return Err(missing());
        }
        let field = &self.table.key.field;
        let key_type = self.table.definition.key_type();
        let read = |rows: Vec<Row>| {
            let value = rows.into_iter().flatten().next();
            let value = value.filter(|value| *value != SqlValue::Null);
            let json: Option<Value> = json_of(value.ok_or_else(missing)?, field);
            json.and_then(|json| Key::from_json(&json, key_type).ok())
                .ok_or_else(|| {
                    Error::new(
                        ErrorKind::IntegrationInvalidResponse,
                        format!("{} returned an invalid key.", self.dialect.name()),
                    )
                })
        };
        answers.into_iter().map(read).collect()
    }

    pub(super) async fn remove(&self, keys: &[Key]) -> Result<()> {
        let statements = self.key_statements(keys, &|table, places| {
            let key = &table.key.text;
            format!("DELETE FROM {} WHERE {key} IN ({places})", table.text)
        })?;
        match statements.as_slice() {
            [] => return self.client.check_open(),
            [only] => return self.client.query(only).await.map(drop),
            _ => {}
        }
        // A transaction, so that a failure deletes nothing.
        let mut transaction = self.client.begin().await?;
        let mut result = Ok(());
        for statement in &statements {
            result = transaction.query(statement).await.map(drop);
            if result.is_err() {
                break;
            }
        }
        self.client.finish(transaction, result).await
    }

    /// Statements for these keys. One statement does not take more than some of them.
    pub(super) fn key_statements(
        &self,
        keys: &[Key],
        text: &dyn Fn(&Table, &str) -> String,
    ) -> Result<Vec<Statement>> {
        let dialect = self.dialect.as_ref();
        let field = &self.table.key.field;
        let parts = keys.chunks(dialect.max_keys().max(1));
        parts
            .map(|keys| {
                let mut writer = Writer::new(dialect);
                let places = keys.iter().map(|key| {
                    let value = encode(dialect, field, &key.to_json())?;
                    writer.bind(value, Slot::Field(field))
                });
                let places = places.collect::<Result<Vec<_>>>()?.join(", ");
                Ok(writer.finish(text(&self.table, &places)))
            })
            .collect()
    }
}
