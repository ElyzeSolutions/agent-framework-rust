//! `test_vector_store.py`: records, indexes, filters and searches.
//!
//! The tests go through the real driver to a server in the test. A `live` test uses a real server when `REDIS_VECTOR_TEST_URL` has
//! its address. It needs Redis Search and JSON, and the test deletes what it writes.

mod codec;
mod filters;
mod indexes;
mod live_indexes;
mod live_records;
mod operations;
mod search;
mod tools;
