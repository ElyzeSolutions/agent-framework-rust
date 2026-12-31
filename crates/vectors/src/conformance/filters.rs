//! Filters mean the same in each store. The filter of this crate for a record in memory is the measure.

use serde_json::Value;

use super::hostile::HOSTILE_TEXTS;
use super::stage::{Failure, Item, Stage, ids, is_refused, items, wrong};
use crate::collection::{Collection, List};
use crate::filter::{Filter, FilterValue, to_condition};

/// Asks the store and the measure.
async fn compare(
    stage: &Stage<'_>,
    collection: &Collection<Item>,
    items: &[Item],
    filter: Filter,
) -> Result<(), Failure> {
    let condition = to_condition(&filter, collection.definition())?;
    let mut expected = Vec::new();
    for item in items {
        if condition.matches(&collection.values_of(item)?)? {
            expected.push(item.id.clone());
        }
    }
    expected.sort_unstable();
    let list = List::new().filter(filter.clone()).top(100);
    match collection.list(list.clone()).await {
        Err(error) if is_refused(&error) => {
            stage.note(&error);
            return Ok(());
        }
        Err(error) => return wrong(format!("{filter:?}: {:?}: {error}", error.kind())),
        Ok(_) => {}
    }
    let ask = || ids(collection, list.clone());
    stage.same(&format!("{filter:?}"), expected, ask).await
}

pub(super) async fn operators(stage: &Stage<'_>) -> Result<(), Failure> {
    let items = items();
    let collection = stage.with_items(&items).await?;
    let none = || FilterValue::Json(Value::Array(Vec::new()));
    let filters = [
        Filter::eq("title", "Owl at night"),
        Filter::eq("title", "owl at night"),
        Filter::eq("rank", 2),
        Filter::eq("price", 0),
        Filter::eq("active", false),
        Filter::eq("note", ""),
        Filter::eq("id", "c"),
        Filter::eq("made_at", "2026-03-02T11:00:00+01:00"),
        // A null is not equal to a value, so `ne` finds it.
        Filter::ne("note", "blue"),
        Filter::ne("rank", 2),
        Filter::gt("rank", 2),
        Filter::gte("rank", 2),
        Filter::lt("price", 1.5),
        Filter::lte("price", 1.5),
        Filter::gt("made_at", "2026-03-02T10:00:00Z"),
        Filter::between("rank", 2, 3),
        Filter::between("made_at", "2026-03-01T10:00:00Z", "2026-03-02T10:00:00Z"),
        Filter::is_in("rank", [1, 5, 77]),
        Filter::is_in("title", ["Stone", "Whale song"]),
        Filter::is_in("title", none()),
        Filter::not_in("rank", [1, 5]),
        Filter::not_in("note", ["blue"]),
        Filter::not_in("rank", none()),
        Filter::is_null("note"),
        Filter::is_not_null("note"),
        Filter::exists("note"),
        Filter::contains("tags", "red"),
        Filter::contains("tags", "re"),
        Filter::contains_any("tags", ["sea", "red"]),
        Filter::contains_any("tags", none()),
        Filter::contains_all("tags", ["animal", "red"]),
        Filter::contains_all("tags", none()),
        Filter::starts_with("title", "Fox"),
        Filter::ends_with("title", "owl"),
        Filter::contains_text("title", "ow"),
        Filter::contains_text("note", "e"),
        Filter::starts_with("title", ""),
    ];
    for filter in filters {
        compare(stage, &collection, &items, filter).await?;
    }
    Ok(())
}

pub(super) async fn groups(stage: &Stage<'_>) -> Result<(), Failure> {
    let items = items();
    let collection = stage.with_items(&items).await?;
    let (is_active, is_two) = (Filter::eq("active", true), Filter::eq("rank", 2));
    let filters = [
        is_active.clone().and(is_two.clone()),
        is_active.clone().or(is_two.clone()),
        !is_active.clone(),
        !is_active.clone().and(is_two.clone()),
        !is_active.clone().or(is_two.clone()),
        // `and` and `or` do not mix without their borders.
        Filter::any([
            is_active.clone().and(Filter::eq("id", "a")),
            Filter::eq("id", "e"),
        ]),
        Filter::all([
            is_active.clone().or(Filter::eq("id", "e")),
            Filter::eq("rank", 5),
        ]),
        // `not` of a condition on a null is true.
        !Filter::eq("note", "blue"),
        !Filter::contains_text("note", "e"),
        !Filter::is_in("note", ["blue"]),
        !Filter::ne("note", "blue"),
        !Filter::is_null("note"),
        !!is_two,
        Filter::all([is_active]),
    ];
    for filter in filters {
        compare(stage, &collection, &items, filter).await?;
    }
    Ok(())
}

/// A value of a person is only a value: it finds itself, and nothing else changes.
pub(super) async fn hostile_values(stage: &Stage<'_>) -> Result<(), Failure> {
    let mut items = items();
    for (index, text) in HOSTILE_TEXTS.iter().enumerate() {
        items.push(Item {
            note: Some((*text).to_owned()),
            tags: vec![(*text).to_owned(), "other".to_owned()],
            ..Item::new(&format!("bad{index:02}"), text, 1, [0.0, 0.0, 1.0])
        });
    }
    let collection = stage.with_items(&items).await?;
    for text in HOSTILE_TEXTS {
        let filters = [
            Filter::eq("title", *text),
            Filter::ne("title", *text),
            Filter::gt("title", *text).and(Filter::eq("title", "no such title")),
            Filter::is_in("title", [*text, "Stone"]),
            Filter::not_in("title", [*text]),
            Filter::contains("tags", *text),
            Filter::contains_any("tags", [*text, "sea"]),
            Filter::contains_all("tags", [*text, "other"]),
            Filter::starts_with("title", *text),
            Filter::ends_with("title", *text),
            Filter::contains_text("title", *text),
            !Filter::eq("note", *text),
        ];
        for filter in filters {
            compare(stage, &collection, &items, filter).await?;
        }
    }
    let (collection, count) = (&collection, items.len());
    let ask = || async move { Ok(ids(collection, List::new().top(100)).await?.len()) };
    stage
        .same("the records after all attacks", count, ask)
        .await
}
