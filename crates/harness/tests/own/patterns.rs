//! Patterns of a model: for names, and for texts.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use agent_framework_harness::files::{
    FileQuery, FileStore, MemoryFileStore, SearchLimits, SearchPattern, WriteMode,
};
use serde::Deserialize;

/// Names, and the ones of them that `fnmatch` of Python takes for each pattern.
#[derive(Deserialize)]
struct Reference {
    names: Vec<String>,
    globs: BTreeMap<String, Vec<String>>,
}

#[tokio::test]
async fn a_pattern_for_names_means_the_same_as_in_python() {
    let reference: Reference = serde_json::from_str(include_str!("globs.json")).unwrap();
    let store = MemoryFileStore::new();
    for name in &reference.names {
        store.write(name, "x", WriteMode::Replace).await.unwrap();
    }
    // Python forgets the empty range and then reads the `!` as "not".
    let mistake = "[b-a!]*";
    let mut different = Vec::new();
    for (glob, expected) in &reference.globs {
        let query = FileQuery::new("", "x").with_glob(glob);
        let results = store.search(&query).await.unwrap();
        let names: Vec<_> = results.iter().map(|result| &result.file_name).collect();
        if names != expected.iter().collect::<Vec<_>>() {
            different.push(glob);
        }
    }
    assert_eq!(different, [mistake]);
}

#[tokio::test]
async fn many_stars_do_not_make_a_pattern_slow() {
    let store = MemoryFileStore::new();
    let name = "a".repeat(4000);
    store.write(&name, "x", WriteMode::Replace).await.unwrap();
    let start = Instant::now();
    let query = FileQuery::new("", "x").with_glob(format!("{}b", "*a".repeat(200)));
    assert_eq!(store.search(&query).await.unwrap(), []);
    assert!(start.elapsed() < Duration::from_secs(5));
}

/// Such a pattern would need much memory, and much time for each letter.
#[test]
fn a_pattern_that_grows_too_much_is_refused() {
    let pattern = r"(((\w{50}){50}){50}){50}";
    assert!(SearchPattern::new(pattern, Duration::from_secs(1)).is_err());
}

#[tokio::test]
async fn a_search_can_have_no_limit() {
    let pattern = SearchPattern::new("x", Duration::MAX).unwrap();
    assert!(pattern.scan("a.txt", "x").unwrap().is_some());
    let store = MemoryFileStore::new();
    store.write("a.txt", "x", WriteMode::Replace).await.unwrap();
    let query = FileQuery::new("", "x").with_limits(SearchLimits {
        time: Duration::MAX,
        ..SearchLimits::default()
    });
    assert_eq!(store.search(&query).await.unwrap().len(), 1);
}
