//! What each store on the driver of MongoDB needs. The store for Azure `DocumentDB` uses it too.
//!
//! Every function has the name of the store as its first argument, for the text of an error.

mod connection;
mod error;
mod keys;
mod record;
mod value;
mod write;

pub use connection::{connect, missing_setting};
pub use error::MongoError;
pub use keys::{
    collection_exists, create_collection, delete_collection, delete_keys, read_all, read_keys,
};
pub use record::{ID, decode_record, encode_record, name_of, take_score, vector_to_bson};
pub use value::{
    Encoded, LARGEST_DOCUMENT, encode, from_bson, plain_bson, refuse_objects, to_bson,
};
pub use write::{Writes, replace_all};
