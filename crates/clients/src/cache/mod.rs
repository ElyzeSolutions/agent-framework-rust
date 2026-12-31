//! Keeps answers of a model, so that the same request is not paid twice.

mod client;
mod entry;
mod key;
mod memory;
mod scope;

pub use client::CachedClient;
pub use memory::MemoryStore;
pub use scope::CacheScope;
