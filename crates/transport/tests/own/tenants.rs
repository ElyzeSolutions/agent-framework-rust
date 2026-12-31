//! A token belongs to one scope in one tenant.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use agent_framework_transport::{
    AccessToken, BoxFuture, CachedCredential, CredentialError, OneTenant, TokenCredential,
    TokenSource, blocking_token, token_from,
};
use futures_util::future::join_all;

/// Gives tokens that say for what they are, and counts them. The tenant `away` never answers.
#[derive(Clone, Default)]
struct Login(Arc<Mutex<BTreeMap<String, usize>>>);

impl Login {
    async fn give(&self, scope: &str, tenant: &str) -> Result<AccessToken, CredentialError> {
        if tenant == "away" {
            std::future::pending::<()>().await;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
        let token = format!("{scope}@{tenant}");
        *self.0.lock().unwrap().entry(token.clone()).or_default() += 1;
        Ok(AccessToken {
            token,
            expires_on: SystemTime::now() + Duration::from_hours(1),
            refresh_on: None,
        })
    }
}

impl TokenSource for Login {
    fn fetch<'a>(&'a self, scope: &'a str) -> BoxFuture<'a, Result<AccessToken, CredentialError>> {
        Box::pin(self.give(scope, "home"))
    }

    fn fetch_of_tenant<'a>(
        &'a self,
        scope: &'a str,
        tenant: &'a str,
    ) -> BoxFuture<'a, Result<AccessToken, CredentialError>> {
        Box::pin(self.give(scope, tenant))
    }
}

/// A source that does not know tenants.
struct Simple;

impl TokenSource for Simple {
    fn fetch<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<AccessToken, CredentialError>> {
        Box::pin(async {
            Ok(AccessToken {
                token: "simple".to_owned(),
                expires_on: SystemTime::now() + Duration::from_hours(1),
                refresh_on: None,
            })
        })
    }
}

#[tokio::test]
async fn two_tenants_never_share_a_token() {
    let login = Login::default();
    let credential = CachedCredential::new(login.clone());
    // The second round uses the tokens that are kept.
    for _ in 0..2 {
        // Ten callers of each kind ask at the same moment.
        let calls = (0..60).map(async |number| {
            let scope = ["mail", "files"][number % 2];
            let (tenant, given) = match number % 3 {
                0 => ("home", credential.token(scope).await),
                1 => ("a", credential.token_of_tenant(scope, "a").await),
                _ => ("b", credential.token_of_tenant(scope, "b").await),
            };
            assert_eq!(given.unwrap(), format!("{scope}@{tenant}"));
        });
        join_all(calls).await;
    }
    let asked = login.0.lock().unwrap().clone();
    assert_eq!(asked.len(), 6);
    assert!(asked.values().all(|count| *count == 1), "{asked:?}");
}

#[tokio::test]
async fn a_tenant_that_does_not_answer_holds_up_no_other_one() {
    let credential = CachedCredential::new(Login::default());
    let away = credential.token_of_tenant("mail", "away");
    let other = credential.token_of_tenant("mail", "a");
    tokio::select! {
        biased;
        _ = away => panic!("nobody answers"),
        token = other => assert_eq!(token.unwrap(), "mail@a"),
    }
}

#[tokio::test]
async fn many_tenants_do_not_fill_the_memory() {
    let login = Login::default();
    let credential = CachedCredential::new(login.clone());
    let ask = |number: usize| {
        let credential = &credential;
        async move {
            let tenant = format!("tenant-{number}");
            credential.token_of_tenant("mail", &tenant).await.unwrap()
        }
    };
    join_all((0..1000).map(ask)).await;
    // One more takes the place of the token that ends first. The others stay.
    ask(1000).await;
    for (count, number) in join_all((0..=1000).map(ask)).await.iter().zip(0..) {
        assert_eq!(*count, format!("mail@tenant-{number}"));
    }
    let asked = login.0.lock().unwrap().values().sum::<usize>();
    assert!((1002..=2002).contains(&asked), "{asked}");
}

#[tokio::test]
async fn a_credential_that_does_not_know_tenants_says_so() {
    let all: [Arc<dyn TokenCredential>; 4] = [
        Arc::new(CachedCredential::new(Simple)),
        Arc::new(token_from(|| async { Ok("simple".to_owned()) })),
        Arc::new(blocking_token(|| Ok("simple".to_owned()))),
        // A shared one passes the question on.
        Arc::new(Arc::new(CachedCredential::new(Simple))),
    ];
    for credential in all {
        assert_eq!(credential.token("mail").await.unwrap(), "simple");
        let error = credential.token_of_tenant("mail", "a").await.unwrap_err();
        let error = error.to_string();
        assert!(error.contains("cannot choose a tenant"), "{error}");
        assert!(error.contains("OneTenant"), "{error}");
    }
}

#[tokio::test]
async fn a_credential_of_one_tenant_serves_only_that_one() {
    let credential = OneTenant::new("Tenant-A", CachedCredential::new(Simple));
    assert_eq!(credential.token("mail").await.unwrap(), "simple");
    let token = credential.token_of_tenant("mail", "tenant-a").await;
    assert_eq!(token.unwrap(), "simple");
    for other in ["tenant-b", ""] {
        let error = credential.token_of_tenant("mail", other).await.unwrap_err();
        assert!(error.to_string().contains("another tenant"), "{error}");
    }
}
