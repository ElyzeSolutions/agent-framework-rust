//! The connection to the server.

use std::error::Error as StdError;
use std::sync::Arc;
use std::time::{Duration, Instant};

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

/// A server between the program and Redis can repeat a command that it does not know, and this one has the password.
#[tokio::test]
async fn a_server_that_repeats_the_login_does_not_bring_it_into_the_error() {
    for (command, words) in [
        (
            "AUTH",
            "ERR unknown command 'AUTH', with args beginning with: 'me' 'pa55word'",
        ),
        ("AUTH", "WRONGPASS pa55word is wrong"),
        (
            "HELLO",
            "ERR unknown command 'HELLO', with args beginning with: '3' 'AUTH' 'me' 'pa55word'",
        ),
        ("HELLO", "NOPERM pa55word has no right"),
    ] {
        let fake = Fake::new().await;
        fake.once(command, Trouble::Refuse(words));
        let login = format!("redis://me:{SECRET}@");
        let mut url = fake.url().replace("redis://", &login);
        if command == "HELLO" {
            url += "?protocol=resp3";
        }
        let settings = RedisSettings::new().url(url);
        let store = history_of(RedisConnection::new(&settings).unwrap());
        let error = store.load(&s1()).await.unwrap_err();
        assert!(!fake.texts(command).is_empty(), "{command}");
        // The program still finds the error of the driver.
        assert!(error.downcast_ref::<redis::RedisError>().is_some());
        let shown = format!("{error} {error:?} {}", error.source().unwrap());
        assert!(!shown.contains(SECRET), "{shown}");
        if !words.starts_with("ERR") {
            assert_eq!(error.kind(), ErrorKind::IntegrationInvalidAuth, "{shown}");
        }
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

/// Without `TCP_NODELAY`, Linux holds a small request back until the server confirms the one before. That takes 40 ms when the server has
/// no answer yet.
#[tokio::test]
async fn a_request_leaves_while_another_one_waits_for_its_answer() {
    let session = s1();
    let mut fastest = Duration::MAX;
    // A busy computer can be slow too, but not each time.
    for _ in 0..5 {
        let fake = Fake::new().await;
        let store = history(&fake);
        // Linux confirms the first packets of a connection at once.
        for _ in 0..30 {
            load(&store).await;
        }
        fake.forget_commands();
        fake.plan(|_| Trouble::Silence);
        let arrive = async |count: usize| {
            while fake.commands("LRANGE").len() < count {
                tokio::task::yield_now().await;
            }
            Instant::now()
        };
        let second = async {
            let start = arrive(1).await;
            tokio::select! {
                _ = store.load(&session) => panic!("the server says nothing"),
                end = arrive(2) => end - start,
            }
        };
        let time = tokio::select! {
            _ = store.load(&session) => panic!("the server says nothing"),
            time = second => time,
        };
        fastest = fastest.min(time);
    }
    assert!(fastest < Duration::from_millis(20), "{fastest:?}");
}
