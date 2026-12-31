//! Finds near vectors.

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::Metric;
use agent_framework_vectors::store::{RawSearch, SearchResult, SearchResults, StoredRecord};
use serde_json::json;

use super::SqlCollection;
use super::read::{names, page};
use crate::decode::decode;
use crate::dialect::{SearchPlan, Slot};
use crate::encode::encode_vector;
use crate::statement::{Statement, Writer};
use crate::value::{Row, SqlValue};

/// The score for a distance.
fn score_of(metric: &Metric, distance: f64) -> f64 {
    match metric {
        Metric::CosineSimilarity => 1.0 - distance,
        Metric::DotProduct => -distance,
        _ => distance,
    }
}

/// The greatest distance that is good enough.
fn cutoff_of(metric: &Metric, threshold: f64) -> f64 {
    match metric {
        // `1 - (1 - x)` can be a little less than `x`. A score that is equal to the threshold must stay.
        Metric::CosineSimilarity => 1.0 - threshold + f64::EPSILON,
        Metric::DotProduct => -threshold,
        _ => threshold,
    }
}

impl SqlCollection {
    pub(super) async fn find(
        &self,
        request: RawSearch,
        options: &JsonMap,
    ) -> Result<SearchResults<StoredRecord>> {
        let store = self.client.name;
        if request.keyword_field.is_some() {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!("{store} supports dense vector search only, not keyword-hybrid search."),
            ));
        }
        let Some((field, settings)) = request.vector_field(&self.table.definition) else {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                "Select a vector field from the collection definition.",
            ));
        };
        let plan = self.dialect.plan(field, settings, options)?;
        if request.vector.is_none() {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!(
                    "{store} has no server-side vectorization; supply a vector or an embedding generator."
                ),
            ));
        }
        let mut writer = Writer::new(self.dialect.as_ref());
        let vector = encode_vector(self.dialect.as_ref(), field, request.vector.clone())?;
        let vector = writer.bind(vector, Slot::Field(field))?;
        let columns = self.table.selected(request.include_vectors);
        let text = self.search_text(&mut writer, &request, &vector, &plan)?;
        let rows = self.search_rows(&plan, &writer.finish(text)).await?;
        let mut results = Vec::with_capacity(rows.len());
        for mut row in rows {
            let distance = match row.pop() {
                Some(SqlValue::Float(distance)) if distance.is_finite() => distance,
                _ => {
                    return Err(Error::new(
                        ErrorKind::IntegrationInvalidResponse,
                        format!("{store} returned a non-finite vector distance."),
                    ));
                }
            };
            let record = decode(store, &columns, row)?;
            let score = score_of(&settings.metric, distance);
            results.push(SearchResult::new(record, score));
        }
        let metadata = JsonMap::from_iter([
            (
                "distance_function".to_owned(),
                json!(settings.metric.as_str()),
            ),
            ("approximate".to_owned(), json!(plan.approximate)),
        ]);
        Ok(SearchResults::new(results).with_metadata(metadata))
    }

    fn search_text(
        &self,
        writer: &mut Writer<'_>,
        request: &RawSearch,
        vector: &str,
        plan: &SearchPlan,
    ) -> Result<String> {
        let wrong = || {
            Error::new(
                ErrorKind::InvalidValue,
                "Select a vector field from the collection definition.",
            )
        };
        let (field, settings) = request
            .vector_field(&self.table.definition)
            .ok_or_else(wrong)?;
        let column = self
            .table
            .columns
            .iter()
            .find(|column| column.field.name() == field.name())
            .ok_or_else(wrong)?;
        let columns = self.table.selected(request.include_vectors);
        let columns = names(self.dialect.as_ref(), &columns);
        let scored = self.dialect.score(&self.table, column, settings, vector);
        let filter = self.filter(writer, request.filter.as_ref())?;
        let mut text = format!(
            "SELECT {columns}, {} FROM {} WHERE t.{} IS NOT NULL AND ({filter}) AND {}",
            scored.distance, scored.from, column.text, scored.is_number
        );
        if let Some(threshold) = request.score_threshold {
            if !threshold.is_finite() {
                return Err(Error::new(
                    ErrorKind::InvalidValue,
                    "score_threshold must be a finite number.",
                ));
            }
            let cutoff = SqlValue::Float(cutoff_of(&settings.metric, threshold));
            let cutoff = writer.bind(cutoff, Slot::Float)?;
            text = format!("{text} AND {} <= {cutoff}", scored.distance);
        }
        let key = format!("t.{}", self.table.key.text);
        let ranking = self.dialect.ranking(&scored.distance, &key, plan);
        let page = page(writer, request.top, request.skip)?;
        Ok(format!("{text} ORDER BY {ranking} {page}"))
    }

    /// Settings are only for this search, so they need its transaction.
    async fn search_rows(&self, plan: &SearchPlan, search: &Statement) -> Result<Vec<Row>> {
        if plan.settings.is_empty() {
            return self.client.query(search).await;
        }
        let mut transaction = self.client.begin().await?;
        let work = async {
            for setting in &plan.settings {
                transaction.query(setting).await?;
            }
            transaction.query(search).await
        };
        let result = work.await;
        self.client.finish(transaction, result).await
    }
}
