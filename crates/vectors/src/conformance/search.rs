//! Search.

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};

use super::stage::{Failure, Item, Stage, floats, is_refused, items, wrong};
use crate::Vector;
use crate::collection::{Collection, Search, UpsertOptions};
use crate::definition::{Element, Field, FieldType, Metric};
use crate::filter::Filter;
use crate::memory::score_of;
use crate::store::SearchMode;

const QUERY: [f32; 3] = [1.0, 0.0, 0.0];

type Result<T, E = agent_framework_types::Error> = std::result::Result<T, E>;

fn query() -> Search {
    Search::vector(QUERY)
}

async fn find(collection: &Collection<Item>, search: Search) -> Result<Vec<String>> {
    let found = collection.search(search).await?.collect().await?;
    Ok(found.into_iter().map(|found| found.record.id).collect())
}

fn names<const N: usize>(names: [&str; N]) -> Vec<String> {
    names.map(str::to_owned).into()
}

pub(super) async fn order_and_pages(stage: &Stage<'_>) -> Result<(), Failure> {
    let collection = &stage.with_items(&items()).await?;
    let ask = || find(collection, query().top(10));
    stage
        .same(
            "the best match comes first",
            names(["a", "b", "c", "d", "e"]),
            ask,
        )
        .await?;
    let ask = || find(collection, query().top(2));
    stage
        .same("the two best matches", names(["a", "b"]), ask)
        .await?;
    let ask = || find(collection, query().top(2).skip(3));
    stage
        .same("the matches after the first three", names(["d", "e"]), ask)
        .await?;
    let ask = || find(collection, query().skip(50));
    stage
        .same("the matches after the last one", names([]), ask)
        .await
}

/// A filter must not look only at the nearest records: here the nearest one that fits is the last one.
pub(super) async fn filter_before_top(stage: &Stage<'_>) -> Result<(), Failure> {
    let collection = &stage.with_items(&items()).await?;
    let ask = || find(collection, query().top(1).filter(Filter::eq("rank", 5)));
    stage
        .same("a far record that fits the filter", names(["e"]), ask)
        .await?;
    let ask = || {
        find(
            collection,
            query().filter(Filter::eq("active", false)).skip(1).top(1),
        )
    };
    stage
        .same("the second record that fits", names(["e"]), ask)
        .await?;
    let ask = || {
        find(
            collection,
            query().filter(Filter::eq("title", "' OR 1=1 --")),
        )
    };
    stage
        .same("the records for a hostile filter", names([]), ask)
        .await
}

pub(super) async fn threshold(stage: &Stage<'_>) -> Result<(), Failure> {
    let collection = &stage.with_items(&items()).await?;
    let ask = || async { Ok(find(collection, query().top(10)).await?.len()) };
    stage
        .same("the matches without a threshold", items().len(), ask)
        .await?;
    let all = collection.search(query().top(10)).await?.collect().await?;
    let Some(middle) = all.get(2).and_then(|found| found.score) else {
        return Err(Failure::NotThere("The search gives no scores.".to_owned()));
    };
    let search = || query().top(10).score_threshold(middle);
    if let Err(error) = find(collection, search()).await {
        if !is_refused(&error) {
            return Err(error.into());
        }
        stage.note(&error);
        return Err(Failure::NotThere(error.message().to_owned()));
    }
    let ask = || find(collection, search());
    stage
        .same("the records with a good score", names(["a", "b", "c"]), ask)
        .await?;
    let ask = || find(collection, search().skip(1).top(1));
    stage
        .same("a page of the records with a good score", names(["b"]), ask)
        .await
}

pub(super) async fn vectors(stage: &Stage<'_>) -> Result<(), Failure> {
    let collection = &stage.with_items(&items()).await?;
    for (search, expected) in [
        (query().top(1), None),
        (query().top(1).include_vectors(), Some(QUERY.to_vec())),
    ] {
        let ask = || async {
            let found = collection.search(search.clone()).await?.collect().await?;
            Ok(found
                .into_iter()
                .next()
                .and_then(|found| found.record.vector))
        };
        stage.same("the vector of a match", expected, ask).await?;
    }
    Ok(())
}

pub(super) async fn empty(stage: &Stage<'_>) -> Result<(), Failure> {
    let collection = &stage.with_items(&[]).await?;
    let ask = || find(collection, query());
    stage
        .same("the matches in an empty collection", names([]), ask)
        .await
}

/// A caller can stop to read in the middle. The collection still works after it.
pub(super) async fn dropped(stage: &Stage<'_>) -> Result<(), Failure> {
    let collection = &stage.with_items(&items()).await?;
    // An index for search can see the records later than a read by key.
    let ask = || find(collection, query().top(1));
    stage
        .same("the best match before the searches", names(["a"]), ask)
        .await?;
    for _ in 0..20 {
        let mut results = collection.search(query().top(5)).await?;
        if results.next().await.transpose()?.is_none() {
            return wrong("A search has no first result.");
        }
        drop(results);
    }
    let ask = || find(collection, query().top(1));
    stage
        .same(
            "the best match after a search that nobody read",
            names(["a"]),
            ask,
        )
        .await
}

/// The score has the meaning of the metric, so a program can change the store and keep its threshold.
pub(super) async fn metrics(stage: &Stage<'_>) -> Result<(), Failure> {
    let Some(metrics) = stage.capabilities()?.metrics else {
        return Err(Failure::NotThere(
            "The store does not say its metrics.".to_owned(),
        ));
    };
    for metric in metrics {
        if matches!(metric, Metric::Default | Metric::Other(_)) {
            continue;
        }
        let change = |field: Field| match field.as_vector() {
            Some(_) => field.metric(metric.clone()),
            None => field,
        };
        let opened = stage.open(stage.item_definition(change)?);
        let collection: Collection<Item> = match opened {
            Ok(collection) => collection,
            // For example a metric that is only for bits.
            Err(error) if is_refused(&error) => {
                stage.note(&error);
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        collection.ensure_exists().await?;
        let items = items();
        stage.write(&collection, &items).await?;
        let collection = &collection;
        let ask = || find(collection, query().top(10));
        let count = || async { Ok(ask().await?.len()) };
        stage
            .same(&format!("the matches with the metric '{metric}'"), 5, count)
            .await?;
        let mut last = None;
        for found in collection.search(query().top(10)).await?.collect().await? {
            let Some(score) = found.score else {
                return wrong(format!("The metric '{metric}' gives no score."));
            };
            let item = items.iter().find(|item| item.id == found.record.id);
            let vector = item
                .and_then(|item| item.vector.clone())
                .unwrap_or_default();
            let expected = score_of(&Vector::from(QUERY), &Vector::from(vector), &metric)?;
            if (score - expected).abs() > 1e-3 {
                return wrong(format!(
                    "The metric '{metric}' gives {score} for '{}', not {expected}.",
                    found.record.id
                ));
            }
            // Equal scores can be a little different after the way through the database.
            if last.is_some_and(|last: f64| {
                (score - last).abs() > 1e-6 && !metric.reaches(last, score)
            }) {
                return wrong(format!(
                    "The metric '{metric}' does not give the best match first."
                ));
            }
            last = Some(score);
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Point {
    id: String,
    #[serde(default)]
    vector: Option<Vector>,
}

/// Each kind of number comes back as it was.
pub(super) async fn elements(stage: &Stage<'_>) -> Result<(), Failure> {
    let Some(elements) = stage.capabilities()?.elements else {
        return Err(Failure::NotThere(
            "The store does not say its kinds of number.".to_owned(),
        ));
    };
    for element in elements {
        let (vector, dimensions) = match element {
            Element::Bit => (
                Vector::Bits(
                    [true, false, true, true, false, false, false, true]
                        .into_iter()
                        .collect(),
                ),
                8,
            ),
            Element::Other(_) => continue,
            _ => (Vector::from(vec![1_i64, 0, 5]).into_element(&element)?, 3),
        };
        let fields = [
            Field::key("id", FieldType::Text),
            Field::vector("vector", dimensions).element(element.clone()),
        ];
        let collection: Collection<Point> = match stage.open(stage.definition(fields)?) {
            Ok(collection) => collection,
            Err(error) if is_refused(&error) => {
                stage.note(&error);
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        collection.ensure_exists().await?;
        let point = Point {
            id: "point".to_owned(),
            vector: Some(vector.clone()),
        };
        stage.write(&collection, &[point]).await?;
        let (collection, vector) = (&collection, &vector);
        let ask = || async move {
            let search = Search::vector(vector.clone()).include_vectors();
            let found = collection.search(search).await?.collect().await?;
            Ok(found
                .into_iter()
                .next()
                .and_then(|found| Some(floats(&found.record.vector?))))
        };
        // Through JSON, bits are a list of bytes.
        let expected = match vector {
            Vector::Bits(bits) => floats(&Vector::U8(bits.bytes().to_vec())),
            vector => floats(vector),
        };
        stage
            .same(
                &format!("a vector of the type '{element}'"),
                Some(expected),
                ask,
            )
            .await?;
    }
    Ok(())
}

pub(super) async fn hybrid(stage: &Stage<'_>) -> Result<(), Failure> {
    if !stage
        .capabilities()?
        .search_modes
        .contains(&SearchMode::KeywordHybrid)
    {
        return Err(Failure::NotThere(
            "The store has no keyword-hybrid search.".to_owned(),
        ));
    }
    let collection = &stage.with_items(&items()).await?;
    let search = |text: &str| Search::text(text).with_vector(QUERY).hybrid().top(5);
    // The record is far from the vector. Only its word can bring it to the front.
    let ask = || async {
        let found = find(collection, search("stone")).await?;
        Ok(found.iter().take(2).any(|id| id == "e"))
    };
    stage
        .same("the word brings its record to the front", true, ask)
        .await?;
    let ask = || find(collection, search("fox").filter(Filter::eq("id", "d")));
    stage
        .same("a hybrid search with a filter", names(["d"]), ask)
        .await?;
    for text in super::HOSTILE_TEXTS {
        let options = UpsertOptions::keep_vectors();
        collection.upsert_with(&items(), &options).await?;
        find(collection, search(text)).await.map_err(|error| {
            Failure::Wrong(format!("A hybrid search for {text:?} fails: {error}"))
        })?;
    }
    Ok(())
}
