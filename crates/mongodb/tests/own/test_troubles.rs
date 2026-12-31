//! What happens when the server or the connection fails.

use std::error::Error as StdError;

use agent_framework_mongodb::driver::MongoError;
use agent_framework_mongodb::{MongoSettings, MongoStore};
use agent_framework_types::{Error, ErrorKind, JsonMap};
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::{List, Search};
use mongodb::bson::{Document, doc};
use serde_json::json;

use crate::fixtures::{keep, ready, record};
use crate::support::{Fake, Trouble};

/// All that a program can print of an error.
fn texts(error: &Error) -> String {
    let mut text = format!("{error} {error:?}");
    let mut source = error.source();
    while let Some(error) = source {
        text = format!("{text} {error} {error:?}");
        source = error.source();
    }
    text
}

fn refused_record(index: i32) -> Document {
    let error = doc! {
        "index": index,
        "code": 121,
        "codeName": "DocumentValidationFailure",
        "errmsg": "secret of a person",
    };
    doc! { "ok": 1, "n": index, "writeErrors": [error] }
}

/// The server answers `ok` also when it refused a record.
#[tokio::test]
async fn a_refused_record_is_an_error() {
    let (fake, table) = ready().await;
    let records: Vec<_> = (1..=3).map(|id| record(id, json!({}))).collect();
    fake.trouble("update", Trouble::Answer(refused_record(1)));
    let error = table.upsert_with(&records, &keep()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    let text = texts(&error);
    assert!(text.contains("1 of 3"), "{text}");
    assert!(text.contains("121 (DocumentValidationFailure)"), "{text}");
    assert!(!text.contains("secret"), "{text}");

    // Without an order the server tries the others too.
    fake.trouble("update", Trouble::Answer(refused_record(0)));
    let options = keep().provider_option("ordered", false);
    let error = table.upsert_with(&records, &options).await.unwrap_err();
    assert!(texts(&error).contains("2 of 3"), "{error}");
}

#[tokio::test]
async fn an_unconfirmed_write_is_an_error() {
    let (fake, table) = ready().await;
    let concern = doc! { "code": 64, "errmsg": "waiting for replication timed out" };
    let answer = doc! { "ok": 1, "n": 1, "writeConcernError": concern };
    fake.trouble("update", Trouble::Answer(answer));
    let records = [record(1, json!({}))];
    let error = table.upsert_with(&records, &keep()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(error.to_string().contains("did not confirm"), "{error}");
}

/// A replacement and a deletion give the same result two times, so a lost connection is no reason to give up.
#[tokio::test]
async fn a_passing_trouble_gets_one_more_try() {
    for trouble in [
        || Trouble::Break,
        || Trouble::Refuse(10_107, "NotWritablePrimary"),
    ] {
        let (fake, table) = ready().await;
        let records = [record(1, json!({}))];
        fake.trouble("update", trouble());
        table.upsert_with(&records, &keep()).await.unwrap();
        assert_eq!(fake.commands("update").len(), 2);
        fake.trouble("delete", trouble());
        table.delete([1]).await.unwrap();
        assert_eq!(fake.commands("delete").len(), 2);
        assert_eq!(fake.table("test").documents.len(), 0);

        fake.forget();
        fake.trouble("update", trouble());
        fake.trouble("update", trouble());
        let error = table.upsert_with(&records, &keep()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Integration);
        assert_eq!(fake.commands("update").len(), 2);
    }
}

#[tokio::test]
async fn an_error_has_the_code_and_not_the_words() {
    let (fake, table) = ready().await;
    for (code, name, kind) in [
        (13, "Unauthorized", ErrorKind::IntegrationInvalidAuth),
        (
            18,
            "AuthenticationFailed",
            ErrorKind::IntegrationInvalidAuth,
        ),
        (50, "MaxTimeMSExpired", ErrorKind::TimedOut),
        (2, "BadValue", ErrorKind::Integration),
    ] {
        fake.trouble("find", Trouble::Refuse(code, name));
        let error = table.list(List::new()).await.unwrap_err();
        assert_eq!(error.kind(), kind);
        let text = texts(&error);
        assert!(text.contains(&format!("{code} ({name})")), "{text}");
        assert!(!text.contains("the words of the server"), "{text}");
        let known = error.downcast_ref::<MongoError>().unwrap();
        assert_eq!(known.code(), Some(code));
        let driver = known.driver().unwrap().to_string();
        assert!(driver.contains("the words of the server"), "{driver}");
    }
    // A search says it in the same way.
    fake.trouble("aggregate", Trouble::Refuse(2, "BadValue"));
    let answer = table.search(Search::vector([1.0, 0.0, 0.0])).await;
    let error = answer.map(drop).unwrap_err();
    assert!(!texts(&error).contains("the words"), "{error}");
}

#[tokio::test]
async fn a_wrong_connection_string_does_not_come_back() {
    for uri in [
        "http://user:hunter2@example.test",
        "mongodb://user:hunter2",
        "mongodb://user:hunter2@example.test/?wrong=hunter2",
        "mongodb://us@er:hunter2@example.test",
    ] {
        let settings = MongoSettings::new().uri(uri).database_name("vectors");
        let Err(error) = MongoStore::connect(&settings).await else {
            continue;
        };
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        let text = texts(&error);
        assert!(!text.contains("hunter2"), "{text}");
    }
}

#[tokio::test]
async fn a_server_that_is_not_there_is_an_error() {
    // The port of a server that has just gone.
    let uri = Fake::new().await.uri();
    let uri = uri.replace("TimeoutMS=2000", "TimeoutMS=100");
    let settings = MongoSettings::new().uri(uri).database_name("vectors");
    let store = MongoStore::connect(&settings).await.unwrap();
    let none = JsonMap::new();
    let error = store.list_collections(&none).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(error.to_string().contains("not reachable"), "{error}");
}
