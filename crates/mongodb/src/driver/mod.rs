//! What each store on the driver of MongoDB needs. The store for Azure `DocumentDB` uses it too.
//!
//! Every function has the name of the store as its first argument, for the text of an error.

mod connection;
mod error;
mod keys;
mod value;
mod write;

pub use connection::{connect, missing_setting};
pub use error::MongoError;
pub use keys::{
    collection_exists, create_collection, delete_collection, delete_keys, read_all, read_keys,
};
pub use value::{Encoded, encode, from_bson, plain_bson, to_bson};
pub use write::{Writes, replace_all};
