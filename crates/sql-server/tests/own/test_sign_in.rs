//! Ways to sign in.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_core::{BoxFuture, Secret};
use agent_framework_sql_server::SqlServerStore;
use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::VectorStore;
use tokio::net::TcpListener;
use tokio::time::timeout;

fn failed(address: &str) -> Error {
    let builder = SqlServerStore::builder().connection_string(address);
    builder.build().err().unwrap()
}

/// The error of a wrong address never quotes it.
#[test]
fn a_wrong_address_stays_secret() {
    for address in [
        "Server=a;Encrypt=perhaps;PWD=private-test-value",
        "Server=a,b,c;PWD=private-test-value",
        "Server=a;PWD=\"private-test-value",
    ] {
        let error = failed(address);
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(
            !format!("{error:?}").contains("private-test-value"),
            "{error:?}"
        );
    }
}

/// The driver would leave these words out and try an empty name.
#[test]
fn a_way_that_the_driver_does_not_know_is_refused() {
    for word in [
        "Authentication=ActiveDirectoryDefault",
        "Trusted_Connection=yes",
        "Integrated Security=SSPI",
    ] {
        let error = failed(&format!("Server=a;{word}"));
        assert_eq!(error.kind(), ErrorKind::Unsupported);
        assert!(error.to_string().contains("token"), "{error}");
    }
    for word in ["Authentication=SqlPassword", "Trusted_Connection=no"] {
        let address = format!("Server=a;UID=a;PWD=b;{word}");
        let builder = SqlServerStore::builder().connection_string(address);
        assert!(builder.build().is_ok());
    }
}

#[tokio::test]
async fn each_new_connection_asks_for_a_token() {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&calls);
    let source = move || -> BoxFuture<'static, Result<Secret>> {
        count.fetch_add(1, Ordering::Relaxed);
        let error = Error::new(ErrorKind::Integration, "no token today");
        Box::pin(std::future::ready(Err(error)))
    };
    let store = SqlServerStore::builder().connection_string("Server=127.0.0.1,1");
    let store = store.token(source).build().unwrap();
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    for expected in 1..3 {
        let error = store.list_collections(&JsonMap::new()).await.unwrap_err();
        assert_eq!(error.to_string(), "no token today");
        assert_eq!(calls.load(Ordering::Relaxed), expected);
    }
}

/// A caller that stops while the store waits for a silent server leaves no place in the pool behind.
#[tokio::test]
async fn a_caller_that_stops_gives_its_place_back() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let address = format!("Server=127.0.0.1,{port};UID=a;PWD=b");
    let store = SqlServerStore::builder().connection_string(address);
    let store = store.build().unwrap();
    let options = JsonMap::new();
    for _ in 0..12 {
        let list = store.list_collections(&options);
        let accept = async { timeout(Duration::from_secs(5), listener.accept()).await };
        tokio::select! {
            result = list => panic!("the server says nothing: {result:?}"),
            accepted = accept => assert!(accepted.is_ok()),
        }
    }
}
