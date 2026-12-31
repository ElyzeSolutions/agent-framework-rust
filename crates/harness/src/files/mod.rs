//! Places for files that a model works with.
//!
//! A [`FileStore`] keeps text files under relative paths. [`MemoryFileStore`] keeps them in the process, [`DiskFileStore`] in a folder,
//! and a store of your own can keep them in another place. No path leaves the store: `..`, absolute paths and links are errors.
//!
//! Line numbers mean the same everywhere: they count the parts of [`split_lines`].

pub(crate) mod answers;
mod disk;
mod edit;
mod error;
mod glob;
mod lines;
mod memory;
mod path;
mod search;
mod store;

pub use disk::DiskFileStore;
pub(crate) use edit::{change, change_file};
pub use error::FileError;
pub(crate) use error::FileResult;
pub(crate) use glob::{Glob, takes};
pub use lines::{line_range, split_lines};
pub use memory::MemoryFileStore;
pub(crate) use path::join;
pub use path::{normal_directory, normal_file};
pub use search::{FileMatch, FileQuery, FileSearchResult, SearchLimits, SearchPattern};
pub use store::{EntryKind, FileEntry, FileStore, WriteMode};
