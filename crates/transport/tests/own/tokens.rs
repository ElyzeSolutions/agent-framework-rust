//! Tokens that are kept.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use agent_framework_transport::{
    AccessToken, BoxFuture, CachedCredential, CredentialError, TokenCredential as _, TokenSource,
};

const HOUR: Duration = Duration::from_hours(1);

/// How long a token lives, and when a new one is wise.
type Times = (Duration, Option<Duration>);

/// Gives tokens with these times, and then fails.
#[derive(Clone, Default)]
struct Login {
    times: Arc<Mutex<Vec<Times>>>,
    count: Arc<AtomicUsize>,
}

impl Login {
    fn new(times: impl IntoIterator<Item = Times>) -> Self {
        let mut times: Vec<_> = times.into_iter().collect();
        times.reverse();
        Self {
            times: Arc::new(Mutex::new(times)),
            count: Arc::default(),
        }
    }

    fn count(&self) -> usize {
        self.count.load(Ordering::Relaxed)
    }
}

impl TokenSource for Login {
    fn fetch<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<AccessToken, CredentialError>> {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(5)).await;
            let count = self.count.fetch_add(1, Ordering::Relaxed) + 1;
            let next = self.times.lock().unwrap().pop();
            let (life, refresh) = next.ok_or("the login service is away")?;
            let now = SystemTime::now();
            Ok(AccessToken {
                token: format!("secret-{count}"),
                expires_on: now + life,
                refresh_on: refresh.map(|time| now + time),
            })
        })
    }
}

fn run<T>(work: impl Future<Output = T>) -> T {
    let mut runtime = tokio::runtime::Builder::new_current_thread();
    runtime.enable_all().build().unwrap().block_on(work)
}

async fn token(credential: &CachedCredential) -> Result<String, CredentialError> {
    credential.token("scope").await
}

#[test]
fn many_requests_at_the_same_time_ask_for_one_token() {
    let login = Login::new([(HOUR, None)]);
    let credential = CachedCredential::new(login.clone());
    run(async {
        let requests = (0..20).map(|_| token(&credential));
        for token in futures_util::future::join_all(requests).await {
            assert_eq!(token.unwrap(), "secret-1");
        }
    });
    assert_eq!(login.count(), 1);
}

#[test]
fn a_token_is_replaced_before_its_end() {
    let soon = Duration::from_mins(4);
    // The first one ends soon. The second one has its time to refresh in the past.
    let login = Login::new([
        (soon, None),
        (HOUR, Some(Duration::ZERO)),
        (HOUR, Some(HOUR)),
    ]);
    let credential = CachedCredential::new(login.clone());
    run(async {
        for expected in ["secret-1", "secret-2", "secret-3", "secret-3"] {
            assert_eq!(token(&credential).await.unwrap(), expected);
        }
    });
    assert_eq!(login.count(), 3);
}

#[test]
fn a_good_token_is_used_when_there_is_no_new_one() {
    let login = Login::new([(Duration::from_mins(4), None)]);
    let credential = CachedCredential::new(login);
    run(async {
        assert_eq!(token(&credential).await.unwrap(), "secret-1");
        assert_eq!(token(&credential).await.unwrap(), "secret-1");
    });
    let dead = CachedCredential::new(Login::new([(Duration::ZERO, None)]));
    run(async {
        token(&dead).await.unwrap();
        let error = token(&dead).await.unwrap_err();
        assert_eq!(error.to_string(), "the login service is away");
    });
}

#[test]
fn a_dropped_request_does_not_stop_the_next_one() {
    let login = Login::new([(HOUR, None)]);
    let credential = CachedCredential::new(login);
    run(async {
        let short = Duration::from_millis(1);
        let first = tokio::time::timeout(short, token(&credential)).await;
        assert!(first.is_err());
        assert_eq!(token(&credential).await.unwrap(), "secret-1");
    });
}

#[test]
fn each_scope_keeps_its_own_token() {
    let login = Login::new([(HOUR, None), (HOUR, None)]);
    let credential = CachedCredential::new(login.clone());
    run(async {
        for _ in 0..3 {
            assert_eq!(credential.token("project").await.unwrap(), "secret-1");
            assert_eq!(credential.token("models").await.unwrap(), "secret-2");
        }
    });
    assert_eq!(login.count(), 2);
}

#[test]
fn a_token_is_never_shown() {
    let token = AccessToken {
        token: "secret".into(),
        expires_on: SystemTime::now(),
        refresh_on: None,
    };
    let credential = CachedCredential::new(Login::default());
    assert!(!format!("{token:?} {credential:?}").contains("secret"));
}
