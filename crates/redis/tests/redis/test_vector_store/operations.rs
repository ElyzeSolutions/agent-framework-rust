//! Writes, reads and deletes.

use agent_framework_redis::Storage;
use agent_framework_types::{ErrorKind, JsonMap};

use crate::records::{STORAGES, keep, one, place, plain, ready};
use crate::support::server::Trouble;

#[tokio::test]
async fn test_failed_pipeline_is_not_reported_as_success() {
    for storage in STORAGES {
        let (fake, table) = ready(storage).await;
        let write = match storage {
            Storage::Json => "JSON.SET",
            Storage::Hash => "HSET",
        };
        // The server refuses one command, or all of them at the end.
        for command in [write, "EXEC"] {
            fake.once(command, Trouble::Refuse("ERR partial EXEC failure"));
            let error = table.upsert_with(&[one()], &keep()).await.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Integration);
            let words = format!("{:?}", std::error::Error::source(&error));
            assert!(words.contains("partial EXEC"), "{words}");
            assert_eq!(fake.keys(), Vec::<String>::new());
        }
    }
}

#[tokio::test]
async fn test_fetch_native_results_excludes_vector_payloads() {
    for storage in STORAGES {
        let (fake, table) = ready(storage).await;
        table.upsert_with(&[one()], &keep()).await.unwrap();
        let read = table.get(["one", "missing"]).await.unwrap();
        assert_eq!(read, [plain(one())]);
        let (command, path) = match storage {
            Storage::Json => ("JSON.GET", "$."),
            Storage::Hash => ("HMGET", ""),
        };
        let names = [
            "record_id",
            "content",
            "number",
            "enabled",
            "tags",
            "payload",
        ];
        let names = names.map(|name| format!("{path}{name}")).join(" ");
        let expected = ["one", "missing"].map(|key| format!("{command} {} {names}", place(key)));
        assert_eq!(fake.texts(command), expected);
    }
}

#[tokio::test]
async fn test_key_delete_is_batched_and_validated_before_io() {
    for storage in STORAGES {
        let (fake, table) = ready(storage).await;
        let keys = (0..201).map(|number: i32| number.to_string());
        table.delete(keys).await.unwrap();
        let deletes = fake.texts("DEL");
        assert_eq!(deletes.len(), 3);
        for command in deletes {
            let mut keys = command.split(' ').skip(1);
            assert!(keys.all(|key| key.starts_with(&place(""))), "{command}");
        }
        fake.forget_commands();
        let error = table.delete(["valid", ""]).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains("nonempty strings"), "{error}");
        assert_eq!(fake.texts(""), Vec::<String>::new());
    }
}

#[tokio::test]
async fn test_empty_batches_do_not_contact_redis() {
    for storage in STORAGES {
        let (fake, table) = ready(storage).await;
        assert_eq!(table.upsert_with(&[], &keep()).await.unwrap(), []);
        let read = table.get(Vec::<String>::new()).await.unwrap();
        assert_eq!(read, Vec::<JsonMap>::new());
        table.delete(Vec::<String>::new()).await.unwrap();
        assert_eq!(fake.texts(""), Vec::<String>::new());
    }
}
