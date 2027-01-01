//! Collections when something goes wrong.

use std::time::Duration;

use agent_framework_redis::redis::{Client, ConnectionInfo, IntoConnectionInfo, ProtocolVersion};
use agent_framework_redis::{RedisConnection, RedisStore, Storage};
use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::Search;
use agent_framework_vectors::store::VectorStore;
use serde_json::json;

use crate::records::{STORAGES, Table, definition, keep, one, place, ready, record, store};
use crate::support::Fake;
use crate::support::server::{Trouble, words};

/// The parts before the broken one are there, and the error says how many.
#[tokio::test]
async fn a_batch_that_stops_in_the_middle_says_how_far_it_came() {
    for storage in STORAGES {
        let (fake, table) = ready(storage).await;
        let mut parts = 0;
        fake.plan(move |command| {
            parts += usize::from(command[0] == b"EXEC");
            if command[0] == b"EXEC" && parts == 3 {
                return Trouble::Refuse("READONLY You can't write against a read only replica.");
            }
            Trouble::None
        });
        let records: Vec<_> = (0..250)
            .map(|index| record(&format!("{index:03}"), json!({})))
            .collect();
        let error = table.upsert_with(&records, &keep()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Integration);
        assert!(error.message().contains("200 of 250"), "{error}");
        assert!(error.message().contains("READONLY"), "{error}");
        assert_eq!(fake.keys().len(), 200);
    }
}

/// A record that cannot be stored stops the batch before its first part.
#[tokio::test]
async fn a_bad_record_at_the_end_stops_the_whole_batch() {
    let deep = (0..200).fold(json!(1), |value, _| json!([value]));
    for storage in STORAGES {
        let (fake, table) = ready(storage).await;
        let mut records: Vec<_> = (0..150)
            .map(|index| record(&index.to_string(), json!({})))
            .collect();
        records.push(record("deep", json!({ "payload": deep })));
        let error = table.upsert_with(&records, &keep()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert_eq!(fake.texts(""), Vec::<String>::new());
    }
}

/// The answer got lost, and somebody else writes the same record. The older values must not come back.
#[tokio::test]
async fn a_write_with_a_lost_answer_is_not_sent_again() {
    for storage in STORAGES {
        for trouble in [Trouble::BreakBefore, Trouble::BreakAfter] {
            let (fake, table) = ready(storage).await;
            fake.once("EXEC", trouble.clone());
            let error = table.upsert_with(&[one()], &keep()).await.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Integration);
            assert!(error.message().contains("not known"), "{error}");
            assert_eq!(fake.commands("EXEC").len(), 1);
            // The caller decides.
            table.upsert_with(&[one()], &keep()).await.unwrap();
            assert_eq!(fake.keys(), [place("one")]);
        }
    }
}

/// The server closed the connection in the meantime. The look at the index before the write opens a new one.
#[tokio::test]
async fn a_write_works_after_a_long_pause() {
    for storage in STORAGES {
        let (fake, table) = ready(storage).await;
        fake.close_all();
        table.upsert_with(&[one()], &keep()).await.unwrap();
        fake.close_all();
        table.delete(["one"]).await.unwrap();
        assert_eq!(fake.keys(), Vec::<String>::new());
    }
}

/// Somebody stores the record again after the delete, and the answer of the delete got lost.
#[tokio::test]
async fn a_lost_answer_of_a_delete_does_not_delete_a_new_record() {
    for has_new in [false, true] {
        let (fake, table) = ready(Storage::Hash).await;
        table.upsert_with(&[one()], &keep()).await.unwrap();
        let (mut is_gone, mut is_late) = (false, !has_new);
        fake.plan(move |command| {
            if command[0] == b"DEL" && !is_gone {
                is_gone = true;
                return Trouble::BreakAfter;
            }
            if is_gone && !is_late && command[0] != b"CLIENT" {
                is_late = true;
                return Trouble::After(vec![words(&["HSET", &place("one"), "content", "new"])]);
            }
            Trouble::None
        });
        let deleted = table.delete(["one"]).await;
        assert_eq!(deleted.is_err(), has_new, "{deleted:?}");
        assert_eq!(fake.keys().len(), usize::from(has_new));
    }
}

/// Somebody makes the collection again after the delete, and the answer of the delete got lost.
#[tokio::test]
async fn a_lost_answer_of_a_delete_does_not_delete_a_new_collection() {
    let (fake, table) = ready(Storage::Hash).await;
    table.upsert_with(&[one()], &keep()).await.unwrap();
    // `ready` has forgotten the command that made the index.
    let other = Fake::new().await;
    let same = Table::open(&store(&other, Storage::Hash), "unit", definition()).unwrap();
    same.ensure_exists().await.unwrap();
    let mut again = Some(vec![
        other.commands("FT.CREATE").remove(0),
        words(&["HSET", &place("new"), "content", "new"]),
    ]);
    let mut is_gone = false;
    fake.plan(move |command| {
        if command[0] == b"FT.DROPINDEX" && !is_gone {
            is_gone = true;
            return Trouble::BreakAfter;
        }
        if is_gone && command[0] != b"CLIENT" {
            return again.take().map_or(Trouble::None, Trouble::After);
        }
        Trouble::None
    });
    table.ensure_deleted().await.unwrap_err();
    assert_eq!(fake.keys(), [place("new")]);
    assert!(table.exists().await.unwrap());
}

/// The first try deleted the index, but its answer got lost. The second one finds nothing, and that is what the caller wants.
#[tokio::test]
async fn a_lost_answer_of_a_delete_is_no_error() {
    let (fake, table) = ready(Storage::Hash).await;
    table.upsert_with(&[one()], &keep()).await.unwrap();
    fake.once("FT.DROPINDEX", Trouble::BreakAfter);
    table.ensure_deleted().await.unwrap();
    assert_eq!(fake.keys(), Vec::<String>::new());
    assert!(!table.exists().await.unwrap());
}

#[tokio::test]
async fn a_silent_server_is_a_timeout_for_a_search() {
    let fake = Fake::new().await;
    let connection = fake.connection().time_limit(Duration::from_millis(50));
    let table = Table::open(&RedisStore::new(connection).unwrap(), "unit", definition()).unwrap();
    table.ensure_exists().await.unwrap();
    fake.once("FT.SEARCH", Trouble::Silence);
    let search = || Search::vector([1.0, 0.0]).vector_field("vector");
    let error = table.search(search()).await.err().unwrap();
    assert_eq!(error.kind(), ErrorKind::TimedOut);
    assert_eq!(
        table
            .search(search())
            .await
            .unwrap()
            .collect()
            .await
            .unwrap()
            .len(),
        0
    );
}

/// Makers of the same collection at the same time all succeed.
#[tokio::test]
async fn many_can_make_a_collection_together() {
    let fake = Fake::new().await;
    let tables = (0..8).map(|_| {
        let table = Table::open(&store(&fake, Storage::Json), "unit", definition()).unwrap();
        async move { table.ensure_exists().await }
    });
    for made in futures_util::future::join_all(tables).await {
        made.unwrap();
    }
    let names = store(&fake, Storage::Json)
        .list_collections(&JsonMap::new())
        .await;
    assert_eq!(names.unwrap(), ["unit"]);
}

/// Redis Search has no index in another database, and the driver changes the answers of the newer protocol.
#[test]
fn a_connection_that_cannot_work_is_refused_at_once() {
    let info: ConnectionInfo = "redis://localhost/".into_connection_info().unwrap();
    let settings = info.redis_settings().clone();
    for settings in [
        settings.clone().set_db(1),
        settings.set_protocol(ProtocolVersion::RESP3),
    ] {
        let info = info.clone().set_redis_settings(settings);
        let client = Client::open(info).unwrap();
        let error = RedisStore::new(RedisConnection::with_client(&client)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
}
