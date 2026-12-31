use std::sync::Mutex;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{ErrorKind, Result};
use agent_framework_media::stores::{
    FileCounts, NewVectorStore, StoreFile, StoreFileList, StoreList, StoreOptions, StoredFile,
    VectorStoreClient, VectorStoreClientExt as _, VectorStoreInfo,
};
use agent_framework_media::{Layers, ServiceInfo};

/// Gives these stores to the questions, one after the other.
#[derive(Default)]
struct Answers(ServiceInfo, Mutex<Vec<Option<VectorStoreInfo>>>);

impl VectorStoreClient for Answers {
    fn info(&self) -> &ServiceInfo {
        &self.0
    }

    fn create(&self, _: NewVectorStore, _: StoreOptions) -> BoxFuture<'_, Result<VectorStoreInfo>> {
        unreachable!("no test makes a store")
    }

    fn find<'a>(
        &'a self,
        _: &'a str,
        options: StoreOptions,
    ) -> BoxFuture<'a, Result<Option<VectorStoreInfo>>> {
        assert_eq!(options.limit, Some(7));
        let answer = self.1.lock().unwrap().remove(0);
        Box::pin(std::future::ready(Ok(answer)))
    }

    fn list(&self, _: StoreOptions) -> StoreList {
        unreachable!("no test lists stores")
    }

    fn delete<'a>(&'a self, _: &'a str, _: StoreOptions) -> BoxFuture<'a, Result<bool>> {
        unreachable!("no test deletes")
    }

    fn add_file<'a>(
        &'a self,
        _: &'a str,
        _: StoreFile,
        _: StoreOptions,
    ) -> BoxFuture<'a, Result<StoredFile>> {
        unreachable!("no test adds a file")
    }

    fn files(&self, _: &str, _: StoreOptions) -> StoreFileList {
        unreachable!("no test lists files")
    }

    fn remove_file<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        _: StoreOptions,
    ) -> BoxFuture<'a, Result<bool>> {
        unreachable!("no test removes a file")
    }
}

fn store(in_progress: u64, failed: u64) -> VectorStoreInfo {
    VectorStoreInfo {
        id: "vs-1".to_owned(),
        files: FileCounts {
            in_progress,
            failed,
            total: 2,
            ..FileCounts::default()
        },
        ..VectorStoreInfo::default()
    }
}

async fn wait(answers: Vec<Option<VectorStoreInfo>>) -> Result<VectorStoreInfo> {
    let client = Answers(ServiceInfo::default(), Mutex::new(answers));
    let client = Layers::<dyn VectorStoreClient>::new(client)
        .configure(|options| options.limit = Some(7))
        .build();
    let pause = Duration::from_secs(1);
    let wait = client.wait_until_ready("vs-1", pause, StoreOptions::default());
    wait.await
}

#[tokio::test(start_paused = true)]
async fn a_program_can_wait_until_a_store_is_ready() {
    let start = tokio::time::Instant::now();
    let answers = vec![Some(store(2, 0)), Some(store(1, 0)), Some(store(0, 1))];
    assert_eq!(wait(answers).await.unwrap().files.failed, 1);
    assert_eq!(start.elapsed(), Duration::from_secs(2));
}

#[tokio::test(start_paused = true)]
async fn the_wait_ends_when_the_store_is_gone() {
    let expired = VectorStoreInfo {
        is_expired: true,
        ..store(1, 0)
    };
    for last in [None, Some(expired)] {
        wait(vec![Some(store(1, 0)), last]).await.unwrap_err();
    }
}

/// The pause can be long, so the wait does not sleep to its end.
#[tokio::test(start_paused = true)]
async fn a_stop_ends_the_wait() {
    let client = Answers(ServiceInfo::default(), Mutex::new(vec![Some(store(1, 0))]));
    let options = StoreOptions {
        limit: Some(7),
        ..StoreOptions::default()
    };
    let stop = options.call.stop.clone();
    let start = tokio::time::Instant::now();
    let wait = client.wait_until_ready("vs-1", Duration::from_secs(60), options);
    let person = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        stop.stop("the person left");
    };
    let (end, ()) = futures_util::future::join(wait, person).await;
    assert_eq!(end.unwrap_err().kind(), ErrorKind::Cancelled);
    assert_eq!(start.elapsed(), Duration::from_secs(1));
}
