//! Parts that give an agent a collection, a history, a memory or a search.
//!
//! - [`CollectionProvider`]: the tools for a collection of the program, with instructions for them.
//! - [`VectorHistory`]: keeps the messages of conversations in a store. [`HistorySearch`] lets the model search in it.
//! - [`ChatMemory`]: remembers old conversations and finds the parts that fit the question.
//! - [`TextSearch`]: gives the model texts that a function of the program finds.

mod chat_memory;
mod collection;
mod history;
mod log_data;
mod messages;
mod msgpack;
mod ready;
mod text_search;
mod time;

pub use chat_memory::{ChatMemory, ChatMemoryBuilder, MemoryScope, MemoryScopes};
pub use collection::{CollectionProvider, CollectionProviderBuilder};
pub use history::{ContentsFormat, HistorySearch, VectorHistory, VectorHistoryBuilder};
pub use log_data::LogData;
pub use text_search::{TextSearch, TextSearchResult};
