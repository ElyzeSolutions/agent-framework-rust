//! Opening, waiting and closing. Rust has no block that does it: a program calls `open` and `close`.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use agent_framework_cosmos::{CosmosMemory, Embedder, Environment, MemoryStore};

use crate::recorder::Recorder;

/// A provider that makes its client, which is this service.
fn owned(recorder: &Arc<Recorder>, prompts: Option<&str>) -> CosmosMemory {
    let client = Arc::clone(recorder);
    let mut builder = CosmosMemory::builder()
        .environment(Environment::empty())
        .cosmos_endpoint("https://test.documents.azure.com:443/")
        .foundry_endpoint("https://test.ai.azure.com")
        .embedding_model("text-embedding-3-large")
        .chat_model("gpt-4o-mini")
        .client_factory(move |_| {
            let client: Arc<Recorder> = Arc::clone(&client);
            Ok(client)
        });
    if let Some(folder) = prompts {
        builder = builder.prompts(folder);
    }
    builder.build().unwrap()
}

struct NoVectors;

impl Embedder for NoVectors {
    fn embed<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Vec<f32>>> {
        Box::pin(async { panic!("nothing to search") })
    }
}

/// The ready client over the fake service.
fn real(fake: &crate::support::Fake) -> CosmosMemory {
    let store = MemoryStore::new(fake.client(), "db1", Arc::new(NoVectors));
    CosmosMemory::builder()
        .memory_client(Arc::new(store))
        .build()
        .unwrap()
}

mod test_context_manager {
    use std::error::Error as _;

    use agent_framework_core::types::{Error, ErrorKind};

    use super::*;
    use crate::recorder::{Call, over};
    use crate::support::Fake;
    use crate::test_context_provider::service;

    #[tokio::test]
    async fn test_enters_and_exits_client() {
        let recorder = service(|_| {});
        let memory = owned(&recorder, None);
        memory.open().await.unwrap();
        memory.close().await;
        assert_eq!(recorder.calls(), [Call::Create, Call::Flushed, Call::Close]);
    }

    #[tokio::test]
    async fn test_provided_client_not_closed() {
        let recorder = service(|_| {});
        let memory = over(&recorder);
        memory.open().await.unwrap();
        memory.close().await;
        assert_eq!(recorder.calls(), [Call::Validate, Call::Flushed]);
    }

    #[tokio::test]
    async fn test_aenter_creates_memory_store_for_owned_client() {
        let recorder = service(|_| {});
        owned(&recorder, None).open().await.unwrap();
        assert_eq!(recorder.calls(), [Call::Create]);
    }

    #[tokio::test]
    async fn test_aenter_validates_supplied_client_without_reinitializing() {
        let recorder = service(|_| {});
        over(&recorder).open().await.unwrap();
        assert_eq!(recorder.calls(), [Call::Validate]);
    }

    #[tokio::test]
    async fn test_aenter_rejects_unvalidated_supplied_client() {
        let cause = Error::new(ErrorKind::Storage, "container 'memories' does not exist");
        let recorder = service(|service| service.topology = Err(cause.clone()));
        let error = over(&recorder).open().await.unwrap_err();
        assert!(error.message().contains("create_memory_store"));
        assert!(
            error
                .message()
                .contains("container 'memories' does not exist")
        );
        let source: &Error = error.source().unwrap().downcast_ref().unwrap();
        assert!(source.is_same(&cause));
        assert_eq!(recorder.calls(), [Call::Validate]);
    }

    #[tokio::test]
    async fn test_aenter_keeps_connected_toolkit_client_connection() {
        let fake = Fake::new();
        for name in ["memories", "memories_turns", "memories_summaries"] {
            fake.table(name, &["/user_id", "/thread_id"]);
        }
        let memory = real(&fake);
        memory.open().await.unwrap();
        memory.close().await;
        let seen = fake.seen();
        assert_eq!(seen.len(), 3);
        assert!(seen.iter().all(|seen| seen.method == "GET"));
        // The client of the program still works.
        memory.memory_client().validate().await.unwrap();
    }

    #[tokio::test]
    async fn test_aenter_rejects_disconnected_toolkit_client() {
        let fake = Fake::new();
        let error = real(&fake).open().await.unwrap_err();
        assert!(
            error
                .message()
                .contains("not connected to existing memory containers")
        );
        assert_eq!(fake.tables().len(), 0);
    }
}

mod test_flush {
    use std::time::Duration;

    use super::*;
    use crate::recorder::{Call, over};
    use crate::test_context_provider::service;

    #[tokio::test(start_paused = true)]
    async fn test_flush_waits_for_pending_tasks() {
        let recorder = service(|service| service.background = Duration::from_secs(3));
        over(&recorder).flush().await;
        assert_eq!(recorder.calls(), [Call::Flushed]);
        // It never waits without end.
        let recorder = service(|service| service.background = Duration::from_mins(50));
        let start = tokio::time::Instant::now();
        over(&recorder).flush().await;
        assert_eq!(start.elapsed(), Duration::from_secs(30));
        assert_eq!(recorder.calls().len(), 0);
    }

    #[tokio::test]
    async fn test_flush_no_tasks_is_noop() {
        real(&crate::support::Fake::new()).flush().await;
    }

    #[tokio::test]
    async fn test_only_closes_owned_client() {
        let recorder = service(|_| {});
        let memory = owned(&recorder, None);
        assert!(memory.owns_client());
        memory.open().await.unwrap();
        memory.close().await;
        let closed = recorder
            .calls()
            .into_iter()
            .filter(|call| *call == Call::Close);
        assert_eq!(closed.count(), 1);
    }
}

mod test_custom_prompts_dir {
    use super::*;
    use crate::recorder::Call;
    use crate::support::logs::logs_of;
    use crate::test_context_provider::service;

    #[tokio::test]
    async fn test_prompts_dir_redirects_pipeline_loader() {
        let recorder = service(|_| {});
        owned(&recorder, Some("/custom/prompts"))
            .open()
            .await
            .unwrap();
        let prompts = Call::Prompts("/custom/prompts".into());
        assert_eq!(recorder.calls(), [Call::Create, prompts]);
    }

    #[tokio::test]
    async fn test_no_prompts_dir_leaves_pipeline_untouched() {
        let recorder = service(|_| {});
        owned(&recorder, None).open().await.unwrap();
        assert_eq!(recorder.calls(), [Call::Create]);
    }

    #[test]
    fn test_supplied_client_ignores_prompts_dir() {
        let recorder = service(|_| {});
        let client: Arc<Recorder> = Arc::clone(&recorder);
        let builder = CosmosMemory::builder()
            .memory_client(client)
            .prompts("/custom/prompts");
        let (memory, logs) = logs_of(|| builder.build().unwrap());
        let text = "prompts_dir is ignored when memory_client is supplied";
        assert!(logs[0].contains(text), "{logs:?}");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            memory.open().await.unwrap();
            memory.close().await;
        });
        assert_eq!(recorder.calls(), [Call::Validate, Call::Flushed]);
    }
}
