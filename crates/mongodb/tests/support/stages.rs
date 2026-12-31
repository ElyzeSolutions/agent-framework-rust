//! The stages of a pipeline.

use mongodb::bson::{Bson, Document, doc};

use super::order::number;
use super::query;
use super::tables::Table;

/// A document on its way, with its score.
type Rows = Vec<(Document, Option<f64>)>;

pub fn run(table: &mut Table, stages: &[Bson]) -> Result<Vec<Document>, String> {
    let mut rows: Rows = Vec::new();
    for (place, stage) in stages.iter().enumerate() {
        let stage = stage.as_document().ok_or("a stage must be a document")?;
        let (name, value) = stage.iter().next().ok_or("a stage must have a name")?;
        let part = value.as_document();
        let part = || part.ok_or(format!("{name} needs a document"));
        let size = || {
            let size = number(value).ok_or(format!("{name} needs a number"))?;
            Ok::<_, String>(size as usize)
        };
        match (place, name.as_str()) {
            (0, "$listSearchIndexes") => {
                let wanted = part()?.get_str("name").ok();
                let indexes = table.search_indexes(wanted).into_iter();
                rows = indexes.map(|index| (index, None)).collect();
            }
            (0, "$vectorSearch") => rows = vector_search(table, part()?)?,
            (0, "$search") => {
                let search = part()?.get_document("cosmosSearch");
                rows = cosmos_search(table, search.map_err(|error| error.to_string())?)?;
            }
            (_, "$set") => {
                for (document, score) in &mut rows {
                    for (field, meta) in part()? {
                        let known =
                            meta.as_document() == Some(&doc! { "$meta": "vectorSearchScore" });
                        assert!(known, "{meta}");
                        document.insert(field.clone(), score.ok_or("no score")?);
                    }
                }
            }
            (_, "$match") => {
                let mut kept = Vec::new();
                for row in rows {
                    if query::fits(part()?, &row.0)? {
                        kept.push(row);
                    }
                }
                rows = kept;
            }
            (_, "$skip") => rows = rows.into_iter().skip(size()?).collect(),
            (_, "$limit") => rows.truncate(size()?),
            (_, "$project") => {
                let projection = part()?;
                for (document, score) in &mut rows {
                    *document = query::project(document, projection, *score);
                }
            }
            (_, other) => return Err(format!("the fake server does not know the stage {other}")),
        }
    }
    Ok(rows.into_iter().map(|(document, _)| document).collect())
}

fn is_true(document: &Document, name: &str) -> bool {
    document.get_bool(name).unwrap_or(false)
}

fn says(document: &Document, name: &str, text: &str) -> bool {
    document.get_str(name).ok() == Some(text)
}

fn numbers(value: Option<&Bson>) -> Option<Vec<f64>> {
    value?.as_array()?.iter().map(number).collect()
}

fn product(left: &[f64], right: &[f64]) -> f64 {
    left.iter()
        .zip(right)
        .map(|(left, right)| left * right)
        .sum()
}

fn cosine(left: &[f64], right: &[f64]) -> f64 {
    product(left, right) / (product(left, left) * product(right, right)).sqrt()
}

fn distance(left: &[f64], right: &[f64]) -> f64 {
    let squares = left
        .iter()
        .zip(right)
        .map(|(left, right)| (left - right).powi(2));
    squares.sum::<f64>().sqrt()
}

/// The best rows, with the biggest score first unless `smallest_first`.
fn best(mut rows: Rows, limit: usize, smallest_first: bool) -> Rows {
    rows.sort_by(|left, right| {
        let order = left.1.unwrap_or(0.0).total_cmp(&right.1.unwrap_or(0.0));
        if smallest_first {
            order
        } else {
            order.reverse()
        }
    });
    rows.truncate(limit);
    rows
}

fn vector_search(table: &Table, search: &Document) -> Result<Rows, String> {
    let text = |name: &str| search.get_str(name).map_err(|error| error.to_string());
    let index = table.search_indexes(Some(text("index")?));
    // The service finds nothing without its index.
    let Some(index) = index.first() else {
        return Ok(Vec::new());
    };
    if !is_true(index, "queryable") {
        return Err("the index is not ready".to_owned());
    }
    let definition = index.get_document("latestDefinition").unwrap();
    let fields = definition.get_array("fields").unwrap().iter();
    let fields: Vec<_> = fields.filter_map(Bson::as_document).collect();
    let is_vector = |field: &&&Document| says(field, "type", "vector");
    let vector = fields.iter().find(is_vector).unwrap();
    let path = text("path")?;
    if !says(vector, "path", path) {
        return Err("the index is for another field".to_owned());
    }
    let filter = search.get_document("filter").ok();
    if let Some(filter) = filter {
        check_paths(filter, &fields)?;
    }
    let limit = number(search.get("limit").ok_or("no limit")?).unwrap();
    let is_exact = is_true(search, "exact");
    match search.get("numCandidates").and_then(number) {
        Some(count) if !is_exact && (limit..=10_000.0).contains(&count) => {}
        None if is_exact => {}
        other => return Err(format!("wrong numCandidates {other:?}")),
    }
    let wanted = numbers(search.get("queryVector")).ok_or("the vector is not a list")?;
    if number(vector.get("numDimensions").unwrap()) != Some(wanted.len() as f64) {
        return Err("the vector has other dimensions than the index".to_owned());
    }
    let mut rows = Vec::new();
    for document in &table.documents {
        let Some(known) = numbers(document.get(path)) else {
            continue;
        };
        if filter.is_some_and(|filter| query::fits(filter, document) != Ok(true)) {
            continue;
        }
        let score = match vector.get_str("similarity").unwrap() {
            "cosine" => f64::midpoint(1.0, cosine(&known, &wanted)),
            "dotProduct" => f64::midpoint(1.0, product(&known, &wanted)),
            "euclidean" => 1.0 / (1.0 + distance(&known, &wanted)),
            other => return Err(format!("unknown similarity {other}")),
        };
        rows.push((document.clone(), Some(score)));
    }
    Ok(best(rows, limit as usize, false))
}

/// A filter of a search works only with the fields of the index.
fn check_paths(filter: &Document, fields: &[&Document]) -> Result<(), String> {
    for (name, test) in filter {
        if matches!(name.as_str(), "$and" | "$or") {
            let parts = test.as_array().into_iter().flatten();
            for part in parts.filter_map(Bson::as_document) {
                check_paths(part, fields)?;
            }
            continue;
        }
        let is_known =
            |field: &&&Document| says(field, "type", "filter") && says(field, "path", name);
        if fields.iter().find(is_known).is_none() {
            return Err(format!("the path {name} needs an index for filters"));
        }
    }
    Ok(())
}

/// The search of Azure `DocumentDB`.
fn cosmos_search(table: &Table, search: &Document) -> Result<Rows, String> {
    let path = search.get_str("path").map_err(|error| error.to_string())?;
    let mut indexes = table.indexes.iter();
    let index = indexes.find(|index| {
        let key = index.get_document("key");
        key.is_ok_and(|key| says(key, path, "cosmosSearch"))
    });
    let options = index.ok_or("the search needs an index")?;
    let options = options.get_document("cosmosSearchOptions").unwrap();
    let wanted = numbers(search.get("vector")).ok_or("the vector is not a list")?;
    let filter = search.get_document("filter").ok();
    let similarity = options.get_str("similarity").unwrap();
    let mut rows = Vec::new();
    for document in &table.documents {
        let Some(known) = numbers(document.get(path)) else {
            continue;
        };
        if let Some(filter) = filter
            && !query::fits(filter, document)?
        {
            continue;
        }
        let score = match similarity {
            "COS" => cosine(&known, &wanted),
            "IP" => product(&known, &wanted),
            "L2" => distance(&known, &wanted),
            other => return Err(format!("unknown similarity {other}")),
        };
        rows.push((document.clone(), Some(score)));
    }
    let limit = number(search.get("k").ok_or("no k")?).unwrap();
    Ok(best(rows, limit as usize, similarity == "L2"))
}
