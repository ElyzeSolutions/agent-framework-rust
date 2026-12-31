//! What happens to the body of an answer that nobody reads to its end.

use agent_framework_core::Agent as _;
use agent_framework_core::types::Result;
use agent_framework_transport::TransportError;
use futures_util::StreamExt;
use futures_util::future::BoxFuture;

use super::*;

/// The stream of a client or of an agent, with the texts of its updates.
trait Texts: Send {
    fn next(&mut self) -> BoxFuture<'_, Option<Result<String>>>;
    fn close(&mut self) -> BoxFuture<'_, Result<()>>;
}

macro_rules! texts {
    ($($stream:ty),*) => {$(
        impl Texts for $stream {
            fn next(&mut self) -> BoxFuture<'_, Option<Result<String>>> {
                Box::pin(async { StreamExt::next(self).await.map(|update| Ok(update?.text())) })
            }

            fn close(&mut self) -> BoxFuture<'_, Result<()>> {
                Box::pin(<$stream>::close(self))
            }
        }
    )*};
}

texts!(
    agent_framework_core::ChatStream,
    agent_framework_core::AgentStream
);

fn open(body: &Gated, caller: Caller) -> Box<dyn Texts> {
    let question = asks(&client(body.clone()));
    match caller {
        Caller::Client => Box::new(question.stream()),
        Caller::Agent => Box::new(question.agent().respond(question.run_request())),
    }
}

/// Reads the first text, and starts to wait for the second one. Then the reader goes away.
async fn leave_while_waiting(body: &Gated, stream: Box<dyn Texts>) {
    let reader = tokio::spawn(async move {
        let mut stream = stream;
        stream.next().await
    });
    body.waiting().await;
    reader.abort();
    assert!(reader.await.unwrap_err().is_cancelled());
}

mod test_agui_chat_client {
    use super::*;

    #[tokio::test]
    async fn test_public_stream_close_releases_http_response() {
        for caller in CALLERS {
            for is_closed in [true, false] {
                let body = Gated::new();
                let mut stream = open(&body, caller);
                let first = in_time(stream.next()).await.unwrap().unwrap();
                assert_eq!(first, "first");
                assert!(body.is_open());
                assert_eq!(body.parts(), 1);
                if is_closed {
                    in_time(stream.close()).await.unwrap();
                    assert!(!body.is_open(), "{caller:?}");
                    // A second call does nothing.
                    in_time(stream.close()).await.unwrap();
                }
                drop(stream);
                assert!(!body.is_open());
                assert_eq!(body.parts(), 1);
            }
        }
    }

    /// The end of a body cannot fail in Rust. So only the first failure is left.
    #[tokio::test]
    async fn test_primary_failure_survives_event_or_http_body_aclose_error() {
        for caller in CALLERS {
            let body = Gated::new();
            let mut stream = open(&body, caller);
            in_time(stream.next()).await.unwrap().unwrap();
            body.release(true);
            let error = in_time(stream.next()).await.unwrap().unwrap_err();
            assert!(error.downcast_ref::<TransportError>().is_some());
            assert!(!body.is_open());
        }
    }

    #[tokio::test]
    async fn test_http_body_task_cancel_survives_aclose_error() {
        for caller in CALLERS {
            let body = Gated::new();
            let mut stream = open(&body, caller);
            in_time(stream.next()).await.unwrap().unwrap();
            leave_while_waiting(&body, stream).await;
            assert!(!body.is_open());
        }
    }

    #[tokio::test]
    async fn test_http_body_iteration_error_survives_aclose_error() {
        for caller in CALLERS {
            let body = Gated::new();
            let mut stream = open(&body, caller);
            assert_eq!(in_time(stream.next()).await.unwrap().unwrap(), "first");
            body.release(true);
            let error = in_time(stream.next()).await.unwrap().unwrap_err();
            let cause = error.downcast_ref::<TransportError>().unwrap();
            assert_eq!(cause.to_string(), "the body broke");
            assert!(in_time(stream.next()).await.is_none());
            assert!(!body.is_open());
        }
    }
}
