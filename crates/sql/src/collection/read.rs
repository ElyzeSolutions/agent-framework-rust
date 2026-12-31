//! Reads records by key and by filter.

use std::collections::{BTreeSet, HashMap};

use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::store::{Condition, ListRequest, StoredRecord};
use agent_framework_vectors::{Field, Key, Order};

use super::SqlCollection;
use crate::decode::decode;
use crate::dialect::{Dialect, Slot};
use crate::filter::plain_field;
use crate::statement::Writer;
use crate::table::Column;
use crate::value::SqlValue;

/// The names of these columns in a statement that reads.
pub(super) fn names(dialect: &dyn Dialect, columns: &[&Column]) -> String {
    let names: Vec<_> = columns
        .iter()
        .map(|column| dialect.selected(&column.field, &format!("t.{}", column.text)))
        .collect();
    names.join(", ")
}

/// The end of a statement with one page.
pub(super) fn page(writer: &mut Writer<'_>, top: usize, skip: usize) -> Result<String> {
    // No table has more rows than this.
    let count = |number: usize| SqlValue::Integer(i64::try_from(number).unwrap_or(i64::MAX));
    let top = writer.bind(count(top), Slot::Integer)?;
    let skip = writer.bind(count(skip), Slot::Integer)?;
    Ok(writer.dialect.page(&top, &skip))
}

impl SqlCollection {
    pub(super) async fn read_keys(
        &self,
        keys: &[Key],
        include_vectors: bool,
    ) -> Result<Vec<StoredRecord>> {
        self.client.check_open()?;
        let columns = self.table.selected(include_vectors);
        let names = names(self.dialect.as_ref(), &columns);
        let unique: Vec<_> = BTreeSet::from_iter(keys).into_iter().cloned().collect();
        let statements = self.key_statements(&unique, &|table, places| {
            format!(
                "SELECT {names} FROM {} t WHERE t.{} IN ({places})",
                table.text, table.key.text
            )
        })?;
        let mut found = HashMap::new();
        for statement in &statements {
            for row in self.client.query(statement).await? {
                let record = decode(self.client.name, &columns, row)?;
                if let Some(key) = record.key(&self.table.definition)? {
                    found.insert(key, record);
                }
            }
        }
        let records = keys.iter().filter_map(|key| found.get(key).cloned());
        Ok(records.collect())
    }

    pub(super) async fn read_page(&self, request: &ListRequest) -> Result<Vec<StoredRecord>> {
        let columns = self.table.selected(request.include_vectors);
        let mut writer = Writer::new(self.dialect.as_ref());
        let filter = self.filter(&mut writer, request.filter.as_ref())?;
        let order = self.order(&request.order_by)?;
        let page = page(&mut writer, request.top, request.skip)?;
        let statement = writer.finish(format!(
            "SELECT {} FROM {} t WHERE {filter} ORDER BY {order} {page}",
            names(self.dialect.as_ref(), &columns),
            self.table.text
        ));
        let rows = self.client.query(&statement).await?;
        let rows = rows.into_iter();
        rows.map(|row| decode(self.client.name, &columns, row))
            .collect()
    }

    pub(super) fn filter(
        &self,
        writer: &mut Writer<'_>,
        filter: Option<&Condition>,
    ) -> Result<String> {
        match filter {
            Some(condition) => writer.condition(condition),
            None => Ok(self.dialect.truth(true).to_owned()),
        }
    }

    /// The order ends with the key, so that pages never repeat or lose a record.
    fn order(&self, order_by: &[(Field, Order)]) -> Result<String> {
        let mut seen = BTreeSet::new();
        let mut parts = Vec::new();
        for (field, order) in order_by {
            let (field, ty) = plain_field(self.client.name, Some(field), false)?;
            if !self.dialect.can_sort(ty) {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    format!("{} ordering is not supported for '{ty}'.", self.client.name),
                ));
            }
            // Only the first place of a field counts, and some databases refuse a second one.
            if seen.insert(field.storage_name()) {
                let column = format!("t.{}", self.dialect.quote(field.storage_name())?);
                parts.push(self.dialect.order(&column, *order));
            }
        }
        if !seen.contains(self.table.key.field.storage_name()) {
            parts.push(format!("t.{} ASC", self.table.key.text));
        }
        Ok(parts.join(", "))
    }
}
