//! The connection to the server.

use std::error::Error as StdError;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::{BoxFuture, HistoryStore};
use agent_framework_redis::{RedisConnection, RedisHistory, RedisSettings};
use agent_framework_transport::BearerToken;
use agent_framework_types::{ErrorKind, Result};

use crate::support::Fake;
use crate::support::server::Trouble;
use crate::support::talk::{history, load, s1};

const SECRET: &str = "pa55word";

fn history_of(connection: RedisConnection) -> RedisHistory {
    let history = RedisHistory::builder(connection).application_id("test-app");
    history.build().unwrap()
}

#[tokio::test]
async fn a_refused_login_says_so_and_shows_no_secret() {
    for (command, words) in [
        ("AUTH", "WRONGPASS invalid username-password pair pa55word"),
        ("LRANGE", "NOAUTH Authentication required. pa55word"),
        ("LRANGE", "NOPERM this user has no permissions pa55word"),
    ] {
        let fake = Fake::new().await;
        fake.once(command, Trouble::Refuse(words));
        let url = fake
            .url()
            .replace("redis://", &format!("redis://me:{SECRET}@"));
        let settings = RedisSettings::new().url(url);
        assert!(!format!("{settings:?}").contains(SECRET));
        let store = history_of(RedisConnection::new(&settings).unwrap());
        assert!(!format!("{store:?}").contains(SECRET), "{store:?}");
        let error = store.load(&s1()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidAuth, "{words}");
        assert!(!error.message().contains(SECRET), "{error}");
        assert_eq!(fake.texts("AUTH"), [format!("AUTH me {SECRET}")]);
    }
}

#[tokio::test]
async fn a_wrong_address_does_not_show_its_password() {
    for url in [
        "redis://me:pa55word@host:port",
        "http://me:pa55word@host",
        "redis://me:pa55word@host/x",
        "redis://me:pa55word@host?pa55word=1",
    ] {
        let error = RedisConnection::new(&RedisSettings::new().url(url)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue, "{url}");
        assert!(!format!("{error:?}").contains(SECRET), "{error:?}");
    }
}

struct NoToken;

impl BearerToken for NoToken {
    fn token(&self) -> BoxFuture<'_, Result<Arc<str>, Box<dyn StdError + Send + Sync>>> {
        Box::pin(async { Err("no identity here".into()) })
    }
}

#[tokio::test]
async fn a_missing_token_is_a_login_error() {
    let fake = Fake::new().await;
    let settings = RedisSettings::new().url(fake.url());
    let store = history_of(RedisConnection::with_token(&settings, NoToken).unwrap());
    let error = store.load(&s1()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidAuth);
    assert_eq!(error.source().unwrap().to_string(), "no identity here");
    assert_eq!(fake.connections(), 0);
}

/// A server that says nothing does not hold a program, and the next command has a new connection.
#[tokio::test]
async fn a_silent_server_is_a_timeout() {
    let fake = Fake::new().await;
    fake.once("LRANGE", Trouble::Silence);
    let store = history_of(fake.connection().time_limit(Duration::from_millis(50)));
    let error = store.load(&s1()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::TimedOut);
    assert_eq!(load(&store).await, []);
}

/// Runs that start at the same time share one connection.
#[tokio::test]
async fn many_readers_open_one_connection() {
    let fake = Fake::new().await;
    let store = history(&fake);
    futures_util::future::join_all((0..50).map(|_| load(&store))).await;
    assert_eq!(fake.connections(), 1);
}

#[tokio::test]
async fn a_server_that_is_not_there_is_an_error() {
    let url = {
        let fake = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        format!("redis://{}", fake.local_addr().unwrap())
    };
    let connection = RedisConnection::new(&RedisSettings::new().url(url)).unwrap();
    let error = history_of(connection).load(&s1()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
}
