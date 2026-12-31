//! Records are written, read and deleted.

use std::collections::BTreeSet;

use agent_framework_types::Result;

use super::stage::{Failure, Item, Stage, ids, ids_in_order, items, wrong};
use crate::collection::{GetOptions, List, UpsertOptions};
use crate::filter::Filter;
use crate::store::Order;

/// Every value comes back as it was, also null, an empty text and an empty list.
pub(super) async fn round_trip(stage: &Stage<'_>) -> Result<(), Failure> {
    let items = items();
    let collection = &stage.with_items(&items).await?;
    let wanted = ["a", "b", "c", "d", "e"];
    let with_vectors = &GetOptions::new().include_vectors();
    let expected = normal(items.clone());
    let ask = || async move { Ok(normal(collection.get_with(wanted, with_vectors).await?)) };
    stage
        .same("the records with their vectors", expected, ask)
        .await?;
    let expected = normal(items.iter().map(Item::without_vector).collect());
    let ask = || async move { Ok(normal(collection.get(wanted).await?)) };
    stage
        .same("the records without vectors", expected.clone(), ask)
        .await?;
    let ask = || async move {
        let list = List::new().order_by("id", Order::Ascending);
        Ok(normal(collection.list(list).await?))
    };
    stage.same("the records of a list", expected, ask).await
}

/// A database can write the same time in another way.
fn normal(mut items: Vec<Item>) -> Vec<Item> {
    for item in &mut items {
        let time = item.made_at.replace("+00:00", "Z").replace(' ', "T");
        item.made_at = match time.split_once('.') {
            Some((time, part)) if part.trim_matches('0') == "Z" => format!("{time}Z"),
            _ => time,
        };
    }
    items
}

pub(super) async fn order_of_keys(stage: &Stage<'_>) -> Result<(), Failure> {
    let collection = &stage.with_items(&items()).await?;
    let ask = || async move {
        let records = collection.get(["d", "missing", "a", "c"]).await?;
        Ok(records.into_iter().map(|item| item.id).collect::<Vec<_>>())
    };
    let expected = ["d", "a", "c"].map(str::to_owned).to_vec();
    stage
        .same("the records in the order of the keys", expected, ask)
        .await?;
    let mut turned = items();
    turned.reverse();
    let keys = collection
        .upsert_with(&turned, &UpsertOptions::keep_vectors())
        .await?;
    let keys: Vec<_> = keys.iter().map(ToString::to_string).collect();
    if keys != ["e", "d", "c", "b", "a"] {
        return wrong(format!(
            "The keys of an upsert are not in the order of the records: {keys:?}"
        ));
    }
    Ok(())
}

/// The new record takes the place of the old one as a whole: an old value does not stay under a new null.
pub(super) async fn replace(stage: &Stage<'_>) -> Result<(), Failure> {
    let collection = &stage.with_items(&items()).await?;
    let new = Item::new("a", "New", 9, [0.0, 0.0, 1.0]);
    stage.write(collection, std::slice::from_ref(&new)).await?;
    let options = &GetOptions::new().include_vectors();
    let ask = || async move { Ok(normal(collection.get_with(["a"], options).await?)) };
    stage.same("the new record", vec![new], ask).await?;
    let count = || async move { Ok(ids(collection, List::new()).await?.len()) };
    stage
        .same("the number of records after a second write", 5, count)
        .await
}

pub(super) async fn delete(stage: &Stage<'_>) -> Result<(), Failure> {
    let collection = &stage.with_items(&items()).await?;
    collection.delete(["b", "missing", "e"]).await?;
    let expected = ["a", "c", "d"].map(str::to_owned).to_vec();
    stage
        .same("the records that stay", expected, || {
            ids(collection, List::new())
        })
        .await
}

pub(super) async fn list_order(stage: &Stage<'_>) -> Result<(), Failure> {
    let collection = &stage.with_items(&items()).await?;
    let (up, down) = (Order::Ascending, Order::Descending);
    let cases = [
        (vec![("rank", up), ("id", down)], ["b", "d", "c", "a", "e"]),
        (vec![("rank", down), ("id", up)], ["e", "a", "c", "d", "b"]),
        (vec![("price", up)], ["e", "d", "", "", "b"]),
        (
            vec![("made_at", down), ("id", up)],
            ["e", "a", "c", "d", "b"],
        ),
        // Null comes last, in both directions.
        (vec![("note", up), ("id", up)], ["d", "c", "a", "b", "e"]),
        (vec![("note", down), ("id", up)], ["a", "c", "d", "b", "e"]),
    ];
    for (fields, expected) in cases {
        let ask = || async {
            let mut list = List::new();
            for (field, order) in &fields {
                list = list.order_by(*field, *order);
            }
            let ids = ids_in_order(collection, list).await?;
            // An empty name stands for any record: these have equal values.
            let ids = ids.into_iter().zip(expected);
            Ok(ids
                .map(|(id, name)| if name.is_empty() { String::new() } else { id })
                .collect())
        };
        let expected: Vec<_> = expected.map(str::to_owned).into();
        stage
            .same(&format!("a list in the order of {fields:?}"), expected, ask)
            .await?;
    }
    let ask = || {
        let list = List::new().order_by("rank", up).order_by("id", up);
        ids_in_order(collection, list.skip(1).top(2))
    };
    let expected = ["c", "d"].map(str::to_owned).to_vec();
    stage
        .same("the second and the third record", expected, ask)
        .await?;
    let ask = || {
        let filter = Filter::eq("active", true);
        ids_in_order(
            collection,
            List::new().filter(filter).order_by("id", up).skip(2),
        )
    };
    stage
        .same("a filter comes before skip", vec!["d".to_owned()], ask)
        .await
}

/// Without an order the store chooses one, and it is the same for each page.
pub(super) async fn pages(stage: &Stage<'_>) -> Result<(), Failure> {
    let items: Vec<_> = (0..25)
        .map(|index| Item::new(&format!("page{index:02}"), "Page", 1, [1.0, 0.0, 0.0]))
        .collect();
    let collection = &stage.with_items(&items).await?;
    let ask = || async move {
        let mut seen = BTreeSet::new();
        let mut count = 0;
        loop {
            let filter = Filter::eq("title", "Page");
            let page = List::new().filter(filter).top(4).skip(count);
            let page = ids_in_order(collection, page).await?;
            if page.is_empty() || count > 100 {
                return Ok((count, seen.len()));
            }
            count += page.len();
            seen.extend(page);
        }
    };
    stage
        .same(
            "all records of all pages, and how many different ones",
            (25, 25),
            ask,
        )
        .await
}

/// More records than one request of the service takes.
pub(super) async fn big_batch(stage: &Stage<'_>) -> Result<(), Failure> {
    let count = stage.suite.batch;
    let items: Vec<_> = (0..count)
        .map(|index| Item::new(&format!("big{index:06}"), "Big", 1, [1.0, 0.0, 0.0]))
        .collect();
    let collection = stage.with_items(&items).await?;
    let keys: Vec<_> = items.iter().map(|item| item.id.as_str()).collect();
    collection.delete(keys).await?;
    let collection = &collection;
    stage
        .same("the records after a big delete", 0, || async move {
            Ok(ids(collection, List::new()).await?.len())
        })
        .await
}

pub(super) async fn same_time(stage: &Stage<'_>) -> Result<(), Failure> {
    let collection = &stage.with_items(&[]).await?;
    let work = (0..10).map(|index| async move {
        let item = Item::new(&format!("at{index}"), "Same time", index, [1.0, 0.0, 0.0]);
        stage.write(collection, &[item]).await
    });
    futures_util::future::try_join_all(work).await?;
    let count = || async move { Ok(ids(collection, List::new().top(20)).await?.len()) };
    stage
        .same("the records of ten writes at the same time", 10, count)
        .await
}
