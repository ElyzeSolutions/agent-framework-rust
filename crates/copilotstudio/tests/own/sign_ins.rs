use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_copilotstudio::{Account, CopilotStudioAgent, SignIn, SignInApp, SignInError};
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{AgentExt, Environment, Secret, Session};
use agent_framework_testkit::in_time;
use agent_framework_transport::BoxFuture;

use crate::listener::listen;
use crate::service::{activity, events};

/// A browser that takes a moment. The token stays in the store.
#[derive(Clone, Default)]
struct Browser {
    questions: Arc<AtomicUsize>,
    token: Arc<Mutex<Option<Secret>>>,
    is_broken: bool,
}

impl SignIn for Browser {
    fn accounts<'a>(
        &'a self,
        app: SignInApp<'a>,
        _: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<Account>, SignInError>> {
        // The cloud of the settings decides which right the token needs.
        assert_eq!(
            app.scopes,
            ["https://api.gov.powerplatform.microsoft.us/.default"]
        );
        let known = self.token.lock().unwrap().is_some();
        Box::pin(async move { Ok(known.then(|| Account::new("1")).into_iter().collect()) })
    }

    fn silent<'a>(
        &'a self,
        _: SignInApp<'a>,
        _: &'a Account,
    ) -> BoxFuture<'a, Result<Option<Secret>, SignInError>> {
        let token = self.token.lock().unwrap().clone();
        Box::pin(async { Ok(token) })
    }

    fn interactive<'a>(
        &'a self,
        _: SignInApp<'a>,
    ) -> BoxFuture<'a, Result<Option<Secret>, SignInError>> {
        Box::pin(async {
            self.questions.fetch_add(1, Ordering::SeqCst);
            tokio::task::yield_now().await;
            if self.is_broken {
                return Err("the browser is closed".into());
            }
            let token = Secret::from("token-of-the-person");
            *self.token.lock().unwrap() = Some(token.clone());
            Ok(Some(token))
        })
    }
}

fn agent(address: &str, browser: Browser) -> CopilotStudioAgent {
    let builder = CopilotStudioAgent::builder().environment(Environment::empty());
    let builder = builder
        .direct_connect_url(address)
        .client_id("app")
        .tenant_id("tenant");
    let builder = builder.cloud(agent_framework_copilotstudio::PowerPlatformCloud::Gov);
    builder.sign_in(browser).build().unwrap()
}

fn known() -> Session {
    let session = Session::new();
    session.set_service_id(Some("c".into()));
    session
}

#[tokio::test]
async fn two_runs_at_the_same_time_ask_the_person_once() {
    let (address, heads) = listen(events(&[activity("message", "answer", "1")])).await;
    let browser = Browser::default();
    let agent = agent(&address, browser.clone());
    let (one, two) = (known(), known());
    let runs = async { tokio::join!(agent.run("a").session(&one), agent.run("b").session(&two)) };
    let (first, second) = in_time(runs).await;
    assert_eq!(
        (first.unwrap().text(), second.unwrap().text()),
        ("answer".into(), "answer".into())
    );
    assert_eq!(browser.questions.load(Ordering::SeqCst), 1);
    let heads = heads.lock().unwrap();
    assert!(
        heads
            .iter()
            .all(|head| head.contains("bearer token-of-the-person"))
    );
}

#[tokio::test]
async fn a_failed_sign_in_says_so_and_sends_nothing() {
    let (address, heads) = listen(String::new()).await;
    let browser = Browser {
        is_broken: true,
        ..Browser::default()
    };
    let error = in_time(agent(&address, browser).run("a"))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AgentInvalidAuth);
    let expected = "Failed to acquire authentication token: the browser is closed";
    assert!(error.to_string().contains(expected), "{error}");
    assert!(heads.lock().unwrap().is_empty());
}
