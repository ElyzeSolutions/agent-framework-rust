//! The state store of the service, and the one in files.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting::{
    CallId, FoundryCheckpointStore, HttpStateStores, LocalStateStores, MemoryStateStores,
    StateStore, StateStores, StoreErrorKind, WriteRule,
};
use agent_framework_testkit::{FakeTransport, HttpReply, ManualClock};
use agent_framework_workflows::CheckpointStorage as _;
use http::{Method, StatusCode};
use serde_json::{Value, json};

fn value(number: i32) -> JsonMap {
    let value = json!({"number": number});
    value.as_object().unwrap().clone()
}

async fn follows_the_rules(stores: &dyn StateStores) {
    let store = stores.open("name", None).await.unwrap();
    let put = |number, rule| store.put("key", value(number), rule, None);
    let kind = |result: Result<String, _>| {
        let error: agent_framework_foundry_hosting::StoreError = result.unwrap_err();
        error.kind()
    };
    assert_eq!(store.get("key", None).await.unwrap(), None);
    let missing = put(0, WriteRule::Same("x")).await;
    assert_eq!(kind(missing), StoreErrorKind::Changed);
    let one = put(1, WriteRule::New).await.unwrap();
    assert_eq!(kind(put(2, WriteRule::New).await), StoreErrorKind::Exists);
    let two = put(2, WriteRule::Same(&one)).await.unwrap();
    let old = put(3, WriteRule::Same(&one)).await;
    assert_eq!(kind(old), StoreErrorKind::Changed);
    let item = store.get("key", None).await.unwrap().unwrap();
    assert_eq!((item.value, &item.etag), (value(2), &two));
    assert!(store.delete("key", Some(&one), None).await.is_err());
    assert!(store.delete("key", Some(&two), None).await.unwrap());
    assert!(!store.delete("key", Some(&two), None).await.unwrap());
    put(4, WriteRule::Always).await.unwrap();
    assert_eq!(store.keys(None, None).await.unwrap().keys, ["key"]);
    let other = stores.open("other", None).await.unwrap();
    assert_eq!(other.get("key", None).await.unwrap(), None);
    assert!(store.get("", None).await.is_err());
}

#[tokio::test]
async fn the_stores_of_this_crate_follow_the_same_rules() {
    follows_the_rules(&MemoryStateStores::new()).await;
    let folder = tempfile::tempdir().unwrap();
    follows_the_rules(&LocalStateStores::new(folder.path())).await;
}

fn files(folder: &Path) -> Vec<String> {
    let files = std::fs::read_dir(folder).unwrap();
    let name = |file: std::io::Result<std::fs::DirEntry>| file.unwrap().file_name();
    let mut names: Vec<_> = files
        .map(|file| name(file).into_string().unwrap())
        .filter(|name| Path::new(name).extension().is_some_and(|end| end == "json"))
        .collect();
    names.sort();
    names
}

/// The name of a store can have the id of a caller in it.
#[tokio::test]
async fn a_name_cannot_leave_the_folder() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("state");
    let stores = LocalStateStores::new(&folder);
    let store = stores.open("../../etc/passwd", None).await.unwrap();
    store
        .put("../key", value(1), WriteRule::New, None)
        .await
        .unwrap();
    assert_eq!(files(&folder), ["Li4vLi4vZXRjL3Bhc3N3ZA.json"]);
    assert_eq!(files(root.path()), [""; 0]);
}

#[tokio::test]
async fn a_file_forgets_old_values_and_gives_pages() {
    let folder = tempfile::tempdir().unwrap();
    let clock = ManualClock::new();
    let stores = LocalStateStores::new(folder.path()).with_clock(Arc::new(clock.clone()));
    let store = stores.open("name", None).await.unwrap();
    for number in 0..45 {
        let key = format!("key-{number}");
        store
            .put(&key, value(number), WriteRule::New, None)
            .await
            .unwrap();
        clock.advance(Duration::from_secs(1));
    }
    let (mut after, mut keys) = (None, Vec::new());
    loop {
        let page = store.keys(after.as_deref(), None).await.unwrap();
        assert!(page.keys.len() <= 20);
        keys.extend(page.keys);
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!((keys.len(), &*keys[0]), (45, "key-44"));
    clock.advance(Duration::from_hours(30 * 24));
    assert_eq!(store.get("key-44", None).await.unwrap(), None);
}

/// Two requests at the same time never lose a value of each other.
#[tokio::test(flavor = "multi_thread")]
async fn writes_at_the_same_time_all_stay() {
    let folder = tempfile::tempdir().unwrap();
    let stores = LocalStateStores::new(folder.path());
    let tasks: Vec<_> = (0..20)
        .map(|number| {
            let stores = stores.clone();
            tokio::spawn(async move {
                let store = stores.open("name", None).await.unwrap();
                let key = format!("key-{number}");
                store
                    .put(&key, value(number), WriteRule::New, None)
                    .await
                    .unwrap();
            })
        })
        .collect();
    for task in tasks {
        task.await.unwrap();
    }
    let store = stores.open("name", None).await.unwrap();
    assert_eq!(store.keys(None, None).await.unwrap().keys.len(), 20);
}

async fn open(service: &FakeTransport) -> Arc<dyn StateStore> {
    let stores = HttpStateStores::new(Arc::new(service.clone()));
    let call = CallId::new("call-1");
    stores.open("a/b", Some(&call)).await.unwrap()
}

#[tokio::test]
async fn the_requests_have_the_form_of_the_service() {
    let service = FakeTransport::new()
        .reply(HttpReply::status(StatusCode::NOT_FOUND, ""))
        .reply(HttpReply::status(StatusCode::CONFLICT, ""))
        .otherwise(HttpReply::json(
            &json!({"id": "x", "etag": "e", "value": {}}),
        ));
    let store = open(&service).await;
    let call = CallId::new("call-2");
    let call = Some(&call);
    store
        .put("k", value(1), WriteRule::New, call)
        .await
        .unwrap();
    store
        .put("k", value(2), WriteRule::Same("e"), call)
        .await
        .unwrap();
    store.get("k", call).await.unwrap();
    store.delete("k", None, call).await.unwrap();
    store.keys(Some("a&b"), call).await.unwrap();
    let sent = service.sent();
    let lines: Vec<String> = sent
        .iter()
        .map(|request| format!("{} {}", request.method, request.path))
        .collect();
    let one = "storage/state_stores/YS9i";
    let version = "?api-version=v1";
    assert_eq!(
        lines,
        [
            format!("GET {one}{version}"),
            format!("POST storage/state_stores{version}"),
            format!("GET {one}{version}"),
            format!("POST {one}/items{version}"),
            format!("PUT {one}/items/aw{version}"),
            format!("GET {one}/items/aw{version}"),
            format!("DELETE {one}/items/aw{version}"),
            format!("GET {one}/items:keys{version}&after=a%26b&order=desc"),
        ]
    );
    assert_eq!(sent[4].headers["if-match"], "e");
    let calls = |number: usize| &sent[number].headers["x-agent-foundry-call-id"];
    assert_eq!((calls(0), calls(5)), (calls(2), calls(7)));
    assert!(calls(5).is_sensitive());
    let made: Value = serde_json::from_slice(&sent[1].body).unwrap();
    let expected = json!({"name": "a/b", "user_isolation": true, "item_ttl_seconds": 2_592_000});
    assert_eq!(made, expected);
}

/// Pages that lead back to each other would keep the reader busy forever.
#[tokio::test]
async fn a_list_of_checkpoints_ends_when_its_pages_come_again() {
    let store = FakeTransport::new().reply(HttpReply::json(&json!({"id": "x"})));
    let service = ["a", "b", "a", "b"].into_iter().fold(store, |store, next| {
        store.reply(HttpReply::json(
            &json!({"data": [], "has_more": true, "last_id": next}),
        ))
    });
    let service = service.otherwise(HttpReply::json(&json!({"data": []})));
    let stores = HttpStateStores::new(Arc::new(service.clone()));
    let store = FoundryCheckpointStore::new(Arc::new(stores), None, "context", None).unwrap();
    assert_eq!(store.list("workflow").await.unwrap().len(), 0);
    assert_eq!(service.sent().len(), 4);
}

/// The body of a refusal can repeat what the user wrote.
#[tokio::test]
async fn an_error_has_no_content() {
    let service = FakeTransport::new()
        .reply(HttpReply::json(&json!({"id": "x"})))
        .otherwise(HttpReply::status(StatusCode::BAD_REQUEST, "private words"));
    let store = open(&service).await;
    let error = store
        .put("secret-key", value(1), WriteRule::Always, None)
        .await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), StoreErrorKind::Invalid);
    let text = format!("{error} {error:?}");
    assert!(!text.contains("private") && !text.contains("secret"));
}

/// A second write could meet the result of the first one, which looks like a conflict.
#[tokio::test(start_paused = true)]
async fn only_a_read_comes_again() {
    let down = || HttpReply::status(StatusCode::SERVICE_UNAVAILABLE, "");
    let service = FakeTransport::new()
        .reply(HttpReply::json(&json!({"id": "x"})))
        .reply(down())
        .reply(down())
        .reply(HttpReply::json(&json!({"value": {}, "etag": "e"})))
        .otherwise(down());
    let store = open(&service).await;
    assert!(store.get("k", None).await.unwrap().is_some());
    let written = store.put("k", value(1), WriteRule::Always, None).await;
    assert_eq!(written.unwrap_err().kind(), StoreErrorKind::Unavailable);
    let sent = service.sent();
    let writes = sent.iter().filter(|request| request.method == Method::PUT);
    assert_eq!((sent.len(), writes.count()), (5, 1));
}
