//! Redis and Valkey for conversations, memories and vectors.
//!
//! - [`RedisHistory`] keeps the messages of conversations. It needs only the lists that each Redis and each Valkey server has.
//! - [`RedisContext`] gives an agent what was said before, also in other conversations. It needs Redis Search.
//! - `RedisStore` is a vector store. It needs Redis Search with `INDEXMISSING` and `INDEXEMPTY`, for example Redis 8. The feature
//!   `vectors` has it. It is on by default, and a program that needs only the other two parts can switch it off.
//!
//! The data has the form of the Python version, so both can work on the same server.
//!
//! ```no_run
//! use agent_framework_agent::ChatAgent;
//! use agent_framework_core::{ChatClient, History};
//! use agent_framework_redis::{RedisConnection, RedisContext, RedisHistory, RedisSettings};
//!
//! # fn run(client: impl ChatClient + 'static) -> agent_framework_types::Result<()> {
//! // The variable `REDIS_URL`, or the server on this machine.
//! let redis = RedisConnection::new(&RedisSettings::from_environment()?)?;
//! let history = RedisHistory::builder(redis.clone()).application_id("shop").max_messages(200).build()?;
//! let memory = RedisContext::builder(redis).application_id("shop").user_id("u-17").build()?;
//! let agent = ChatAgent::builder(client).provider(History::new(history)).provider(memory).build();
//! # Ok(())
//! # }
//! ```
//!
//! # Limits
//!
//! - One server, or a service that looks like one. The crate does not follow the parts of a cluster.
//! - A command is an error after 60 seconds without an answer. [`RedisConnection::time_limit`] changes it.
//! - Redis can lose the newest writes in a crash. What it keeps depends on the settings of the server.
//!
//! # Filters of the vector store
//!
//! They need `Field::indexed`. An indexed text has up to 4096 bytes and no white space at its
//! ends. Numbers can be compared. Texts can be equal or not, and a list can contain a text. With `Storage::Hash` a value cannot be null;
//! with `Storage::Json` it can, but the index cannot find null among texts. Whatever is not possible is an error and never a wrong result.

mod connection;
mod context;
mod error;
mod hex;
mod history;
mod index;
mod settings;
#[cfg(feature = "vectors")]
mod vectors;

pub use connection::RedisConnection;
pub use context::{Distance, RedisContext, RedisContextBuilder, RedisMemory};
pub use history::{RedisHistory, RedisHistoryBuilder};
#[cfg(feature = "vectors")]
pub use index::Storage;
/// The driver. Its types are a part of this crate, so a program needs the same version.
pub use redis;
pub use settings::RedisSettings;
#[cfg(feature = "vectors")]
pub use vectors::RedisStore;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
