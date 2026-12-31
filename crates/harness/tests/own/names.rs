//! A name leads to its own file, and never to one with a similar name.

use agent_framework_harness::files::{
    DiskFileStore, EntryKind, FileQuery, FileStore, MemoryFileStore, WriteMode,
};

const NAMES: [&str; 4] = [
    "report.txt",
    " report.txt",
    "report.txt ",
    "\u{a0}report.txt",
];

async fn found(store: &dyn FileStore, directory: &str, words: &str) -> Vec<String> {
    let query = FileQuery::new(directory, words).recursive();
    let results = store.search(&query).await.unwrap();
    results.into_iter().map(|result| result.file_name).collect()
}

async fn listed(store: &dyn FileStore, directory: &str) -> Vec<String> {
    let entries = store.list(directory).await.unwrap().into_iter();
    entries.map(|entry| entry.name).collect()
}

/// Windows has no names with a space at the end.
#[cfg(unix)]
#[tokio::test]
async fn names_with_spaces_at_the_ends_are_files_of_their_own() {
    let folder = tempfile::tempdir().unwrap();
    let disk = DiskFileStore::new(folder.path()).unwrap();
    let memory = MemoryFileStore::new();
    let stores: [&dyn FileStore; 2] = [&disk, &memory];
    for store in stores {
        for directory in ["", " notes ", "notes"] {
            let path = |name: &str| match directory {
                "" => name.to_owned(),
                directory => format!("{directory}/{name}"),
            };
            for (number, name) in NAMES.iter().enumerate() {
                let text = format!("text {number}");
                let path = path(name);
                let write = store.write(&path, &text, WriteMode::CreateNew);
                write.await.unwrap();
            }
            let mut sorted = NAMES;
            sorted.sort_unstable();
            let entries = store.list(directory).await.unwrap().into_iter();
            let files = entries.filter(|entry| entry.kind == EntryKind::File);
            let files: Vec<_> = files.map(|entry| entry.name).collect();
            assert_eq!(files, sorted);
            for (number, name) in NAMES.iter().enumerate() {
                let text = format!("text {number}");
                assert_eq!(found(store, directory, &text).await, [*name]);
                let read = store.read(&path(name)).await.unwrap();
                assert_eq!(read.as_deref(), Some(&*text));
                assert!(store.has_file(&path(name)).await.unwrap());
            }
            // Each one goes alone.
            for (number, name) in NAMES.iter().enumerate() {
                assert!(store.delete(&path(name)).await.unwrap());
                assert!(!store.has_file(&path(name)).await.unwrap());
                for left in &NAMES[number + 1..] {
                    assert!(store.has_file(&path(left)).await.unwrap(), "{left:?}");
                }
            }
        }
        // The directories have names of their own too.
        assert_eq!(
            listed(store, "").await.len(),
            if store.place().is_some() { 2 } else { 0 }
        );
        store.create_directory(" made").await.unwrap();
        assert!(!store.delete_directory("made").await.unwrap());
        assert!(store.delete_directory(" made").await.unwrap());
    }
}

/// `\` is a separator in a path, but a letter in a name on Unix. A search must not show the text of one file under the name of another.
#[cfg(unix)]
#[tokio::test]
async fn a_name_that_no_path_can_reach_is_not_shown() {
    let folder = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(folder.path().join(name), text).unwrap();
    std::fs::create_dir(folder.path().join("a")).unwrap();
    std::fs::create_dir(folder.path().join("  ")).unwrap();
    write("a/b.txt", "right");
    write("a\\b.txt", "wrong");
    write("  /c.txt", "wrong");
    write("C:d.txt", "wrong");
    write("   ", "wrong");
    let store = DiskFileStore::new(folder.path()).unwrap();
    assert_eq!(found(&store, "", "right|wrong").await, ["a/b.txt"]);
    assert_eq!(listed(&store, "").await, ["a"]);
    // Such a file still protects its directory.
    write("a/x\\y", "wrong");
    assert!(store.delete("a/b.txt").await.unwrap());
    assert_eq!(listed(&store, "a").await, [""; 0]);
    assert!(!store.delete_directory("a").await.unwrap());
}
