//! The server refuses the token of a person, and the program gets a new one.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{BoxFuture, Values};
use agent_framework_mcp::{
    CallHeaders, Credentials, McpError, McpServer, McpServerBuilder, Refusal, RefusalKind,
};
use agent_framework_testkit::in_time;
use http::{HeaderMap, HeaderValue};
use serde_json::{Value, json};

use crate::support::fake::{text_result, tool};
use crate::support::gate::Gate;
use crate::support::http::{HttpServer, Request, Response, legacy_start};
use crate::support::record::Recorder;
use crate::support::text;

/// The program that has the tokens.
#[derive(Default)]
struct Source {
    token: Mutex<&'static str>,
    /// The answers to the next refusals.
    next: Mutex<VecDeque<Result<Option<CallHeaders>>>>,
    refusals: Mutex<Vec<Refusal>>,
    has_no_person: bool,
    /// The person signs in when this door opens.
    door: Option<Gate>,
    wait: Duration,
    was_dropped: Arc<AtomicBool>,
}

fn headers(token: &str) -> CallHeaders {
    let value = HeaderValue::from_str(&format!("Bearer {token}")).unwrap();
    let header = (http::header::AUTHORIZATION, value);
    CallHeaders::new(HeaderMap::from_iter([header]))
}

impl Source {
    fn new(token: &'static str, next: impl IntoIterator<Item = &'static str>) -> Self {
        let next = next
            .into_iter()
            .map(|token| Ok(Some(headers(token).of("ada"))));
        Self {
            token: Mutex::new(token),
            next: Mutex::new(next.collect()),
            ..Self::default()
        }
    }

    fn asked(&self) -> usize {
        self.refusals.lock().unwrap().len()
    }
}

struct Dropped(Arc<AtomicBool>);

impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// The server keeps the credentials, and the test looks at them.
struct Shared(Arc<Source>);

impl Credentials for Shared {
    fn headers<'a>(&'a self, _values: &'a Values) -> BoxFuture<'a, Result<CallHeaders>> {
        let call = headers(*self.0.token.lock().unwrap());
        let call = if self.0.has_no_person {
            call
        } else {
            call.of("ada")
        };
        Box::pin(async move { Ok(call) })
    }

    fn headers_after<'a>(
        &'a self,
        _values: &'a Values,
        refusal: &'a Refusal,
    ) -> BoxFuture<'a, Result<Option<CallHeaders>>> {
        Box::pin(async move {
            let _dropped = Dropped(Arc::clone(&self.0.was_dropped));
            self.0.refusals.lock().unwrap().push(refusal.clone());
            if let Some(door) = &self.0.door {
                door.pass().await;
            }
            tokio::time::sleep(self.0.wait).await;
            self.0.next.lock().unwrap().pop_front().unwrap_or(Ok(None))
        })
    }
}

const CHALLENGE: &str = r#"Bearer error="invalid_token", scope="read", resource_metadata="https://mcp.example.com/meta""#;
const RIGHTS: &str = r#"Bearer error="insufficient_scope", scope="write admin""#;

/// What the server says to a token. `None`: it is good.
type Rule = Arc<dyn Fn(&str, &Request) -> Option<Response> + Send + Sync>;

fn refuse(status: u16, challenge: &str) -> Response {
    Response::status(status).with("www-authenticate", challenge)
}

/// Accepts only this token.
fn only(token: &'static str) -> Rule {
    Arc::new(move |given, _| (given != token).then(|| refuse(401, CHALLENGE)))
}

async fn site(is_legacy: bool, rule: Rule) -> HttpServer {
    HttpServer::start(move |request| {
        let given = request.header("authorization").unwrap_or_default();
        let given = given.trim_start_matches("Bearer ");
        if let Some(refused) = rule(given, request) {
            return refused;
        }
        if is_legacy && let Some(start) = legacy_start(request) {
            return start;
        }
        let hints = json!({"resultType": "complete", "ttlMs": 0, "cacheScope": "private"});
        let mut result = match request.rpc() {
            "server/discover" => {
                json!({"supportedVersions": ["2026-07-28"], "capabilities": {"tools": {}}})
            }
            "tools/list" => json!({"tools": [tool("a")]}),
            _ => text_result("done"),
        };
        let Value::Object(hints) = hints else {
            unreachable!()
        };
        result.as_object_mut().unwrap().extend(hints);
        request.result(result)
    })
    .await
}

fn builder(http: &HttpServer, source: &Arc<Source>) -> McpServerBuilder {
    let credentials = Arc::new(Shared(Arc::clone(source)));
    McpServer::http("docs", http.url()).credentials(credentials)
}

async fn call(server: &McpServer) -> Result<String> {
    let values = Values::new();
    let result = in_time(server.call_tool("a", JsonMap::new(), &values)).await;
    result.map(|contents| text(&contents))
}

fn cause(error: &Error) -> &McpError {
    error.downcast_ref().expect("an error of this crate")
}

#[tokio::test]
async fn a_connection_can_start_with_an_old_token() {
    for is_legacy in [false, true] {
        let http = site(is_legacy, only("t-2")).await;
        let source = Arc::new(Source::new("t-1", ["t-2"]));
        let server = builder(&http, &source).build().unwrap();
        in_time(server.connect(&Values::new())).await.unwrap();
        *source.token.lock().unwrap() = "t-2";
        assert_eq!(call(&server).await.unwrap(), "done");
        in_time(server.close()).await;
        let refusals = source.refusals.lock().unwrap().clone();
        let [refusal] = &refusals[..] else {
            panic!("not one question: {refusals:?}");
        };
        assert_eq!(refusal.kind, RefusalKind::SignInNeeded);
        assert_eq!(refusal.scopes, ["read"]);
        let place = refusal.resource_metadata.as_deref();
        assert_eq!(place, Some("https://mcp.example.com/meta"));
        assert_eq!(refusal.challenge.as_deref(), Some(CHALLENGE));
        assert_eq!(crate::token(&refusal.sent), "t-1");
        assert!(!format!("{refusal:?}").contains("t-1"));
        let repeated = Refusal::sign_in(Some(
            r#"Bearer scope="secret-1", resource_metadata="secret-1""#,
        ));
        let shown = format!("{:?}", repeated.of(headers("secret-1").headers));
        assert!(!shown.contains("secret-1"), "{shown}");
    }
}

/// The connection stays, and the tool runs one time.
#[tokio::test]
async fn a_token_can_end_while_the_connection_is_open() {
    for is_legacy in [false, true] {
        let has_ended = Arc::new(AtomicBool::new(false));
        let ended = Arc::clone(&has_ended);
        let rule: Rule = Arc::new(move |given, _| {
            let good = if ended.load(Ordering::SeqCst) {
                "t-2"
            } else {
                "t-1"
            };
            (given != good).then(|| Response::status(401))
        });
        let http = site(is_legacy, rule).await;
        let source = Arc::new(Source::new("t-1", ["t-2"]));
        let server = builder(&http, &source).build().unwrap();
        in_time(server.connect(&Values::new())).await.unwrap();
        has_ended.store(true, Ordering::SeqCst);
        assert_eq!(call(&server).await.unwrap(), "done");
        assert_eq!(source.asked(), 1);
        let start = if is_legacy {
            "initialize"
        } else {
            "server/discover"
        };
        assert_eq!(http.calls(start).len(), 1);
        // The first one was refused, so the tool did not run.
        assert_eq!(http.calls("tools/call").len(), 2);
        in_time(server.close()).await;
    }
}

#[tokio::test]
async fn a_second_refusal_is_the_end() {
    let http = site(false, only("t-9")).await;
    let source = Arc::new(Source::new("t-1", ["t-2", "t-3"]));
    let server = builder(&http, &source).build().unwrap();
    let error = call(&server).await.unwrap_err();
    let expected = McpError::SignInNeeded {
        challenge: Some(CHALLENGE.to_owned()),
    };
    assert_eq!(*cause(&error), expected);
    // The start with the new protocol and the one with the old protocol are two requests at the most.
    assert!(source.asked() <= 2, "{}", source.asked());
}

#[tokio::test]
async fn a_call_that_needs_more_rights_goes_out_with_them() {
    let rule: Rule = Arc::new(|given, request| {
        let is_missing = request.rpc() == "tools/call" && given != "t-2";
        is_missing.then(|| refuse(403, RIGHTS))
    });
    let http = site(false, rule).await;
    let source = Arc::new(Source::new("t-1", ["t-2"]));
    let server = builder(&http, &source).build().unwrap();
    assert_eq!(call(&server).await.unwrap(), "done");
    let refusal = source.refusals.lock().unwrap().pop().unwrap();
    assert_eq!(refusal.kind, RefusalKind::MoreRightsNeeded);
    assert_eq!(refusal.scopes, ["write", "admin"]);
    in_time(server.close()).await;
}

/// A new token cannot help when the person may not do it at all.
#[tokio::test]
async fn a_plain_no_of_the_server_asks_nobody() {
    for challenge in [
        None,
        Some("Bearer"),
        Some(r#"Bearer error="invalid_request""#),
    ] {
        let rule: Rule = Arc::new(move |_, request| {
            let no = Response::status(403);
            let no = challenge.map_or_else(|| no.clone(), |challenge| refuse(403, challenge));
            (request.rpc() == "tools/call").then_some(no)
        });
        let http = site(false, rule).await;
        let source = Arc::new(Source::new("t-1", ["t-2"]));
        let server = builder(&http, &source).build().unwrap();
        let error = call(&server).await.unwrap_err();
        assert!(
            matches!(cause(&error), McpError::Forbidden { .. }),
            "{error:?}"
        );
        assert_eq!(source.asked(), 0);
        in_time(server.close()).await;
    }
}

/// Persons without an id can share a connection. One must not get the token of another.
#[tokio::test]
async fn nobody_is_asked_for_headers_without_a_person() {
    let http = site(false, only("t-2")).await;
    let source = Arc::new(Source {
        has_no_person: true,
        ..Source::new("t-1", ["t-2"])
    });
    let server = builder(&http, &source).build().unwrap();
    let error = call(&server).await.unwrap_err();
    assert!(
        matches!(cause(&error), McpError::SignInNeeded { .. }),
        "{error:?}"
    );
    assert_eq!(source.asked(), 0);
}

#[tokio::test]
async fn a_token_of_another_person_does_not_go_out() {
    let (recorder, _guard) = Recorder::start();
    let http = site(false, only("t-2")).await;
    for other in [
        headers("t-2"),
        headers("t-2").of("bob"),
        headers("t-2").of("ada").within("x"),
    ] {
        let source = Arc::new(Source::new("t-1", []));
        source.next.lock().unwrap().push_back(Ok(Some(other)));
        let server = builder(&http, &source).build().unwrap();
        call(&server).await.unwrap_err();
    }
    let tokens = http.seen();
    let mut tokens = tokens
        .iter()
        .filter_map(|request| request.header("authorization"));
    assert!(tokens.all(|token| token == "Bearer t-1"));
    let log = recorder.warnings().concat();
    assert!(
        log.contains("another person") && !log.contains("t-2"),
        "{log}"
    );
}

#[tokio::test]
async fn a_failure_of_the_program_leaves_the_error_of_the_server() {
    let (recorder, _guard) = Recorder::start();
    let http = site(false, only("t-2")).await;
    let source = Arc::new(Source::new("t-1", []));
    let failure = Error::new(ErrorKind::Storage, "the vault k-1 is closed");
    source.next.lock().unwrap().push_back(Err(failure));
    let server = builder(&http, &source).build().unwrap();
    let error = call(&server).await.unwrap_err();
    assert!(
        matches!(cause(&error), McpError::SignInNeeded { .. }),
        "{error:?}"
    );
    let log = recorder.warnings().concat();
    assert!(log.contains("Storage") && !log.contains("k-1"), "{log}");
}

/// The person signs in one time for all calls that wait, and may take longer than a request.
#[tokio::test]
async fn many_calls_wait_for_one_sign_in() {
    let http = site(false, only("t-2")).await;
    let source = Arc::new(Source {
        wait: Duration::from_millis(1500),
        ..Source::new("t-1", ["t-2"])
    });
    let limit = Duration::from_millis(700);
    let server = builder(&http, &source)
        .request_timeout(limit)
        .discovery_timeout(limit);
    let server = server.build().unwrap();
    let calls = (0..5).map(|_| call(&server));
    for result in futures_util::future::join_all(calls).await {
        assert_eq!(result.unwrap(), "done");
    }
    assert_eq!(source.asked(), 1);
    in_time(server.close()).await;
}

/// The connection is open already, so the server refuses each call for itself.
#[tokio::test]
async fn calls_that_are_refused_together_ask_one_time() {
    let has_ended = Arc::new(AtomicBool::new(false));
    let ended = Arc::clone(&has_ended);
    let rule: Rule = Arc::new(move |given, _| {
        let good = if ended.load(Ordering::SeqCst) {
            "t-2"
        } else {
            "t-1"
        };
        (given != good).then(|| refuse(401, CHALLENGE))
    });
    let http = site(false, rule).await;
    let source = Arc::new(Source {
        wait: Duration::from_millis(300),
        ..Source::new("t-1", ["t-2"])
    });
    let server = builder(&http, &source).build().unwrap();
    call(&server).await.unwrap();
    has_ended.store(true, Ordering::SeqCst);
    let calls = (0..5).map(|_| call(&server));
    for result in futures_util::future::join_all(calls).await {
        assert_eq!(result.unwrap(), "done");
    }
    assert_eq!(source.asked(), 1);
    in_time(server.close()).await;
}

#[tokio::test]
async fn the_sign_in_goes_away_with_the_last_call() {
    let http = site(false, only("t-2")).await;
    let door = Gate::new();
    let source = Arc::new(Source {
        door: Some(door.clone()),
        ..Source::new("t-1", ["t-2"])
    });
    let server = builder(&http, &source).build().unwrap();
    let work = tokio::spawn(async move { call(&server).await });
    door.arrival().await;
    assert!(!source.was_dropped.load(Ordering::SeqCst));
    work.abort();
    work.await.unwrap_err();
    in_time(async {
        while !source.was_dropped.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
}
