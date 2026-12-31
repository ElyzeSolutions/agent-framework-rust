use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_harness::files::{
    FileEntry, FileError, FileQuery, FileStore, SearchLimits, WriteMode,
};
use agent_framework_testkit::in_time;
use tokio::sync::Notify;

use crate::stores::{Call, Changed, PlainStore, shared, write};

const NEEDLE: &str = "needle";

/// A store that finds its files in an index and not with a list of each directory.
struct Indexed {
    files: PlainStore,
    names: BoxedNames,
}

type BoxedNames = Box<dyn Fn() -> BoxFuture<'static, Vec<String>> + Send + Sync>;

impl FileStore for Indexed {
    fn write<'a>(
        &'a self,
        path: &'a str,
        text: &'a str,
        mode: WriteMode,
    ) -> BoxFuture<'a, Result<(), FileError>> {
        self.files.write(path, text, mode)
    }

    fn read<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<Option<String>, FileError>> {
        self.files.read(path)
    }

    fn delete<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<bool, FileError>> {
        self.files.delete(path)
    }

    fn list<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Vec<FileEntry>, FileError>> {
        panic!("the index knows the files");
    }

    fn has_file<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<bool, FileError>> {
        self.files.has_file(path)
    }

    fn create_directory<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<(), FileError>> {
        self.files.create_directory(path)
    }

    fn find_candidates<'a>(
        &'a self,
        _: &'a FileQuery,
    ) -> BoxFuture<'a, Result<Vec<String>, FileError>> {
        let names = (self.names)();
        Box::pin(async { Ok(names.await) })
    }
}

/// Three files match, and the index names one. A store must name each file that can match. Here it does not, to show that the search
/// reads what the index says.
#[tokio::test]
async fn base_search_narrows_through_the_hook_async() {
    let store = Indexed {
        files: PlainStore::default(),
        names: Box::new(|| Box::pin(async { vec!["f1.txt".to_owned()] })),
    };
    for number in 0..3 {
        let text = format!("alpha\n{NEEDLE}\n");
        write(&store, &format!("f{number}.txt"), &text).await;
    }
    let results = store.search(&FileQuery::new("", NEEDLE).recursive()).await;
    let results = results.unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].file_name, "f1.txt");
    assert_eq!(results[0].matching_lines[0].line_number, 2);
}

/// Drops a search during the first call of this kind, and counts the calls.
async fn dropped_at(at: Call) -> usize {
    let (count, began) = (Arc::new(AtomicUsize::new(0)), Arc::new(Notify::new()));
    let files = shared(&Arc::new(PlainStore::default()));
    for number in 0..20 {
        write(&*files, &format!("dir{number}/f.txt"), NEEDLE).await;
    }
    let (calls, tell) = (Arc::clone(&count), Arc::clone(&began));
    let store = Changed::asking(files, move |call, _| {
        let is_it = call == at;
        if is_it {
            calls.fetch_add(1, Ordering::SeqCst);
            tell.notify_one();
        }
        async move {
            if is_it {
                tokio::task::yield_now().await;
            }
            Ok(())
        }
    });
    let query = FileQuery::new("", NEEDLE).recursive();
    in_time(async {
        // The stop comes first, before the search takes its next step.
        tokio::select! {
            biased;
            () = began.notified() => (),
            _ = store.search(&query) => panic!("The search came to its end."),
        }
    })
    .await;
    // Nothing works on without its caller.
    tokio::time::sleep(Duration::from_millis(20)).await;
    count.load(Ordering::SeqCst)
}

/// In .NET a token stops the search, and a store can ignore it. In Rust the caller drops the search, and no store can go on.
#[tokio::test]
async fn base_search_stops_walking_when_cancelled_even_if_the_store_ignores_the_token_async() {
    assert_eq!(dropped_at(Call::List).await, 1);
}

#[tokio::test]
async fn base_search_stops_scanning_when_read_cancels_async() {
    assert_eq!(dropped_at(Call::Read).await, 1);
}

/// The time limit also holds while the index works, and while a file comes.
#[tokio::test(start_paused = true)]
async fn base_search_passes_deadline_token_to_discovery_and_read_async() {
    let limits = SearchLimits {
        time: Duration::from_secs(5),
        ..SearchLimits::default()
    };
    let query = FileQuery::new("", NEEDLE).with_limits(limits);
    let silent = Indexed {
        files: PlainStore::default(),
        names: Box::new(|| Box::pin(std::future::pending())),
    };
    let found = store_error(&silent, &query).await;
    assert!(matches!(found, FileError::TimedOut(_)), "{found:?}");

    let files = shared(&Arc::new(PlainStore::default()));
    write(&*files, "f.txt", NEEDLE).await;
    let store = Changed::asking(files, |call, _| async move {
        if call == Call::Read {
            std::future::pending::<()>().await;
        }
        Ok(())
    });
    let found = store_error(&*store, &query).await;
    assert!(matches!(found, FileError::TimedOut(_)), "{found:?}");
}

async fn store_error(store: &dyn FileStore, query: &FileQuery) -> FileError {
    store.search(query).await.unwrap_err()
}
