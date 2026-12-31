//! A store of somebody else gets a search from the trait, and its line numbers are right.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_harness::files::{
    FileEntry, FileError, FileQuery, FileSearchResult, FileStore, SearchPattern, WriteMode,
    line_range, split_lines,
};
use serde_json::json;

use super::tools;
use crate::stores::{Call, Changed, PlainStore, found, write};
use crate::support::call_json;

/// The other methods of a store around [`PlainStore`].
macro_rules! as_plain {
    () => {
        fn write<'a>(
            &'a self,
            path: &'a str,
            text: &'a str,
            mode: WriteMode,
        ) -> BoxFuture<'a, Result<(), FileError>> {
            self.0.write(path, text, mode)
        }

        fn read<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<Option<String>, FileError>> {
            self.0.read(path)
        }

        fn delete<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<bool, FileError>> {
            self.0.delete(path)
        }

        fn list<'a>(
            &'a self,
            directory: &'a str,
        ) -> BoxFuture<'a, Result<Vec<FileEntry>, FileError>> {
            self.0.list(directory)
        }

        fn has_file<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<bool, FileError>> {
            self.0.has_file(path)
        }

        fn create_directory<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<(), FileError>> {
            self.0.create_directory(path)
        }
    };
}

#[tokio::test]
async fn test_store_without_search_now_works_and_stays_aligned() {
    let store = PlainStore::default();
    let raw = "header\x0cintro\nDEBUG = 1\nkeep me\nDEBUG = 2\n";
    write(&store, "cfg.txt", raw).await;
    let query = FileQuery::new("", "keep me").recursive();
    let results = store.search(&query).await.unwrap();
    assert_eq!(results.len(), 1);
    let line = &results[0].matching_lines[0];
    let number = i64::try_from(line.line_number).unwrap();
    let same = line_range(raw, number, Some(number)).unwrap();
    assert_eq!(same, [&*line.line]);
    let same = split_lines(raw).nth(line.line_number - 1);
    assert_eq!(same, Some("keep me\n"));
}

#[tokio::test]
async fn test_base_traversal_walks_a_non_root_directory() {
    let store = PlainStore::default();
    for path in ["docs/a.txt", "docs/sub/b.txt", "other/c.txt", "top.txt"] {
        write(&store, path, "needle\n").await;
    }
    let query = FileQuery::new("docs", "needle");
    assert_eq!(found(&store, query.clone()).await, ["a.txt"]);
    let deep = found(&store, query.recursive()).await;
    assert_eq!(deep, ["a.txt", "sub/b.txt"]);
}

#[tokio::test]
async fn test_base_search_reapplies_glob_and_recursion_when_a_store_over_returns() {
    struct TooMany(PlainStore);

    impl FileStore for TooMany {
        as_plain!();

        fn find_candidates<'a>(
            &'a self,
            _: &'a FileQuery,
        ) -> BoxFuture<'a, Result<Vec<String>, FileError>> {
            let all = self.0.all().into_iter().map(|(path, _)| path).collect();
            Box::pin(async { Ok(all) })
        }
    }

    let store = TooMany(PlainStore::default());
    for path in ["top.md", "notes.txt", "nested/deep.md"] {
        write(&store, path, "needle\n").await;
    }
    let query = FileQuery::new("", "needle");
    let markdown = query.clone().with_glob("*.md").recursive();
    let names = found(&store, markdown).await;
    assert_eq!(names, ["nested/deep.md", "top.md"]);
    assert_eq!(found(&store, query).await, ["notes.txt", "top.md"]);
}

#[tokio::test]
async fn test_base_search_skips_files_read_cannot_decode() {
    let plain = Arc::new(PlainStore::default());
    let store = Changed::asking(plain, |call, path| async move {
        match (call, &*path) {
            (Call::Read, "binary.bin") => Err(FileError::Refused("not UTF-8".to_owned())),
            _ => Ok(()),
        }
    });
    write(&*store, "binary.bin", "ignored needle").await;
    write(&*store, "good.txt", "needle\n").await;
    let query = FileQuery::new("", "needle").recursive();
    assert_eq!(found(&*store, query).await, ["good.txt"]);
}

#[tokio::test]
async fn test_grep_accepts_an_override_that_uses_the_published_primitive() {
    /// A store with a search of its own.
    struct OwnSearch(PlainStore);

    impl FileStore for OwnSearch {
        as_plain!();

        fn search<'a>(
            &'a self,
            query: &'a FileQuery,
        ) -> BoxFuture<'a, Result<Vec<FileSearchResult>, FileError>> {
            Box::pin(async move {
                let pattern = SearchPattern::new(&query.pattern, Duration::from_secs(10))?;
                let mut results = Vec::new();
                for (name, text) in self.0.all() {
                    results.extend(pattern.scan(&name, &text)?);
                }
                Ok(results)
            })
        }
    }

    let store = Arc::new(OwnSearch(PlainStore::default()));
    let raw = "header\x0cintro\nDEBUG = 1\nkeep me\nDEBUG = 2\n";
    write(&*store, "cfg.txt", raw).await;
    let turn = tools(store).await;
    let pattern = json!({"regex_pattern": "keep me"});
    let results = call_json(&turn, "file_access_grep", pattern).await;
    assert_eq!(results[0]["matching_lines"][0]["line_number"], 3);
}
