//! The client of the Vector Stores API.

use std::time::Duration;

use agent_framework_core::types::ErrorKind;
use agent_framework_media::stores::{
    NewVectorStore, StoreFile, StoreOptions, StoredFileStatus, VectorStoreClient as _,
};
use agent_framework_testkit::{FakeTransport, HttpReply};
use http::StatusCode;
use serde_json::{Value, json};

use crate::media::{all, stores};
use crate::requests::run;

const DAY: Duration = Duration::from_hours(24);

fn store(status: &str) -> Value {
    json!({
        "id": "vs_1", "object": "vector_store", "name": "Manuals", "created_at": 1_613_677_385,
        "usage_bytes": 120, "status": status, "metadata": {"team": "support"},
        "file_counts": {"in_progress": 1, "completed": 2, "failed": 3, "cancelled": 4, "total": 10},
    })
}

fn file(status: &str, error: Value) -> Value {
    json!({"id": "file-1", "status": status, "last_error": error, "attributes": {"year": 2026}})
}

fn answers(body: &Value) -> FakeTransport {
    FakeTransport::new().reply(HttpReply::json(body))
}

#[test]
fn a_new_store_has_its_files_and_its_end() {
    let service = answers(&store("in_progress"));
    let new = NewVectorStore {
        name: Some("Manuals".into()),
        file_ids: vec!["file-1".into()],
        expires_after: Some(DAY + Duration::from_secs(1)),
        ..NewVectorStore::default()
    };
    let store = run(stores(&service).create(new, StoreOptions::default())).unwrap();
    assert_eq!(service.paths(), ["POST vector_stores"]);
    let body = json!({
        "name": "Manuals", "file_ids": ["file-1"], "expires_after": {"anchor": "last_active_at", "days": 2},
    });
    assert_eq!(service.bodies(), [body]);
    assert_eq!(store.id, "vs_1");
    assert_eq!(store.name.as_deref(), Some("Manuals"));
    assert_eq!(store.size, Some(120));
    assert_eq!(
        store.created_at.as_deref(),
        Some("2021-02-18T19:43:05.000000Z")
    );
    assert_eq!(store.additional_properties["team"], "support");
    assert!(!store.is_expired);
    let counts = store.files;
    let counts = [
        counts.in_progress,
        counts.completed,
        counts.failed,
        counts.cancelled,
        counts.total,
    ];
    assert_eq!(counts, [1, 2, 3, 4, 10]);
}

/// Zero days would mean "never" for one reader and "now" for another one.
#[test]
fn a_store_without_time_is_refused() {
    let service = FakeTransport::new();
    let new = NewVectorStore {
        expires_after: Some(Duration::ZERO),
        ..NewVectorStore::default()
    };
    let error = run(stores(&service).create(new, StoreOptions::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(service.sent().is_empty());
}

#[test]
fn a_store_can_be_found_and_deleted() {
    let service = answers(&store("expired"))
        .reply(HttpReply::json(&json!({"id": "vs_1", "deleted": true})))
        .otherwise(HttpReply::status(StatusCode::NOT_FOUND, "{}"));
    let client = stores(&service);
    run(async {
        let found = client.find("vs_1", StoreOptions::default()).await.unwrap();
        assert!(found.unwrap().is_expired);
        assert!(
            client
                .delete("vs_1", StoreOptions::default())
                .await
                .unwrap()
        );
        assert!(
            !client
                .delete("vs_1", StoreOptions::default())
                .await
                .unwrap()
        );
        assert_eq!(
            client.find("vs_1", StoreOptions::default()).await.unwrap(),
            None
        );
    });
    assert_eq!(
        service.paths()[..2],
        ["GET vector_stores/vs_1", "DELETE vector_stores/vs_1"]
    );
}

#[test]
fn files_go_in_and_out_of_a_store() {
    let failed = file(
        "failed",
        json!({"code": "unsupported_file", "message": "No text inside"}),
    );
    let service = answers(&file("in_progress", Value::Null))
        .reply(HttpReply::json(
            &json!({"data": [failed], "has_more": false}),
        ))
        .reply(HttpReply::json(&json!({"id": "file-1", "deleted": true})));
    let client = stores(&service);
    run(async {
        let options = StoreOptions::default;
        let added = client
            .add_file("vs_1", StoreFile::new("file-1"), options())
            .await
            .unwrap();
        assert_eq!(added.status, StoredFileStatus::InProgress);
        assert_eq!(added.attributes["year"], 2026);
        let list = all(client.files("vs_1", options())).await.unwrap();
        assert_eq!(list[0].status, StoredFileStatus::Failed);
        assert_eq!(list[0].problem.as_deref(), Some("No text inside"));
        assert!(
            client
                .remove_file("vs_1", "file-1", options())
                .await
                .unwrap()
        );
    });
    let expected = [
        "POST vector_stores/vs_1/files",
        "GET vector_stores/vs_1/files",
        "DELETE vector_stores/vs_1/files/file-1",
    ];
    assert_eq!(service.paths(), expected);
    assert_eq!(service.bodies()[0], json!({"file_id": "file-1"}));
}

#[test]
fn a_list_has_at_most_so_many_stores() {
    let page = json!({"data": [store("completed"), store("completed")], "has_more": true, "last_id": "vs_1"});
    let service = FakeTransport::new().otherwise(HttpReply::json(&page));
    let options = StoreOptions {
        limit: Some(3),
        ..StoreOptions::default()
    };
    assert_eq!(run(all(stores(&service).list(options))).unwrap().len(), 3);
    let expected = [
        "GET vector_stores?limit=3",
        "GET vector_stores?limit=1&after=vs_1",
    ];
    assert_eq!(service.paths(), expected);
}

#[test]
fn a_hostile_id_leaves_no_folder() {
    let service = FakeTransport::new();
    let error = run(all(stores(&service).files("..", StoreOptions::default()))).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(service.sent().is_empty());
}

/// The service counts whole days. A store must not go earlier than asked for.
#[test]
fn a_part_of_a_day_is_a_day() {
    for (time, days) in [
        (Duration::from_millis(1), 1),
        (DAY, 1),
        (DAY + Duration::from_nanos(1), 2),
    ] {
        let service = answers(&store("completed"));
        let new = NewVectorStore {
            expires_after: Some(time),
            ..NewVectorStore::default()
        };
        run(stores(&service).create(new, StoreOptions::default())).unwrap();
        assert_eq!(service.bodies()[0]["expires_after"]["days"], days);
    }
}
