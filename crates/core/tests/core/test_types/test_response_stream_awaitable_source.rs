//! `TestResponseStreamAwaitableSource`: something must be awaited to get the source.

use agent_framework_core::ResponseStream;
use agent_framework_core::types::Error;
use futures_util::FutureExt as _;

use super::{combine, read_texts, updates};

#[tokio::test]
async fn test_awaitable_stream_source() {
    let open = || async { updates(2) };
    let task = tokio::spawn(open());
    let ready = std::future::ready(updates(2));
    let task = async move {
        Ok(ResponseStream::from_updates(
            task.await.map_err(Error::other)?,
            combine,
        ))
    };
    for mut stream in [
        ResponseStream::from_updates(open().flatten_stream(), combine),
        ResponseStream::from_updates(ready.flatten_stream(), combine),
        ResponseStream::from_future(task),
    ] {
        assert_eq!(read_texts(&mut stream).await, ["update_0", "update_1"]);
    }
}

/// A program can also open the source first, and see its error before it reads.
#[tokio::test]
async fn test_await_stream() {
    let open = || async { updates(2) };
    let mut stream = ResponseStream::from_updates(open().await, combine);
    assert_eq!(read_texts(&mut stream).await, ["update_0", "update_1"]);
}
