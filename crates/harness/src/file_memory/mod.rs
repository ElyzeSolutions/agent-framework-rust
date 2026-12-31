//! Notes that the model writes for itself.
//!
//! The notes of a session are files in one folder of a [`FileStore`](crate::files::FileStore), without folders below it. A note can
//! have a description. The file `memories.md` has the names and descriptions of the first 50 notes, and the model gets it at the start
//! of each run.

mod names;
mod notes;
mod provider;
mod schemas;
mod texts;

pub use provider::FileMemoryProvider;
