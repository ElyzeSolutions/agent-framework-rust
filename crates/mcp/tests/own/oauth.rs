//! The complete sign-in: a server, its authorization server and a person with a browser.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{BoxFuture, Values};
use agent_framework_mcp::oauth::{
    Browser, Client, MemoryStore, Page, Returned, SignIn, SignInBuilder, SignInProblem, TokenStore,
};
use agent_framework_mcp::{Credentials as _, McpError, McpServer, Refusal};
use agent_framework_testkit::in_time;
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use reqwest::Url;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::support::fake::{text_result, tool};
use crate::support::gate::Gate;
use crate::support::http::{HttpServer, Request, Response};
use crate::support::record::Recorder;
use crate::support::text;

const BACK: &str = "http://127.0.0.1:8765/callback";
const RESOURCE: &str = "/.well-known/oauth-protected-resource/mcp";
const AUTHORITY: &str = "/.well-known/oauth-authorization-server/tenant";

/// What the two servers know and do. Both are at one port.
#[derive(Default)]
struct World {
    /// The rights of each good token.
    tokens: HashMap<String, Vec<String>>,
    /// The challenge of each code, and the rights that the person gave.
    codes: HashMap<String, (String, String)>,
    /// The refresh tokens that are still good, with their rights.
    refresh: HashMap<String, String>,
    count: u32,
    /// The life of a token in seconds.
    life: u64,
    /// The right that a call of the tool needs.
    needs: Option<&'static str>,
    /// Gives this in place of the rights that the program asked for.
    gives: Option<&'static str>,
    /// Changes the answer of a path.
    changes: HashMap<&'static str, Change>,
    hides_metadata_address: bool,
}

type Change = Arc<dyn Fn(Value) -> Response + Send + Sync>;

fn fields(text: &str) -> HashMap<String, String> {
    let url = Url::parse(&format!("form:x?{text}")).unwrap();
    url.query_pairs().into_owned().collect()
}

impl World {
    fn give(&mut self, scope: String) -> Response {
        self.count += 1;
        let (token, refresh) = (
            format!("access-{}", self.count),
            format!("refresh-{}", self.count),
        );
        let scope = self.gives.map_or(scope, str::to_owned);
        let scopes = scope.split(' ').map(str::to_owned).collect();
        self.tokens.insert(token.clone(), scopes);
        self.refresh.insert(refresh.clone(), scope.clone());
        Response::json(json!({
            "access_token": token,
            "token_type": "bearer",
            "expires_in": self.life,
            "refresh_token": refresh,
            "scope": scope,
        }))
    }

    fn token(&mut self, request: &Request) -> Response {
        let refuse = |error: &str| {
            let mut response = Response::json(json!({"error": error}));
            response.status = 400;
            response
        };
        let form = fields(request.body.as_str().unwrap());
        let is_good = match form["grant_type"].as_str() {
            "authorization_code" => {
                let Some((challenge, scope)) = self.codes.remove(&form["code"]) else {
                    return refuse("invalid_grant");
                };
                let proof = URL_SAFE_NO_PAD.encode(Sha256::digest(&form["code_verifier"]));
                (proof == challenge && form["redirect_uri"] == BACK).then_some(scope)
            }
            // Each one is good one time.
            _ => self.refresh.remove(&form["refresh_token"]),
        };
        is_good.map_or_else(|| refuse("invalid_grant"), |scope| self.give(scope))
    }

    fn mcp(&self, base: &str, request: &Request) -> Response {
        let token = request.header("authorization").unwrap_or_default();
        let token = token.trim_start_matches("Bearer ");
        let place = if self.hides_metadata_address {
            String::new()
        } else {
            format!(r#", resource_metadata="{base}{RESOURCE}""#)
        };
        let refuse = |status, text: &str| {
            Response::status(status).with("www-authenticate", &format!("Bearer {text}{place}"))
        };
        let Some(scopes) = self.tokens.get(token) else {
            return refuse(401, r#"realm="docs""#);
        };
        let mut result = match request.rpc() {
            "server/discover" => {
                json!({"supportedVersions": ["2026-07-28"], "capabilities": {"tools": {}}})
            }
            "tools/list" => json!({"tools": [tool("a")]}),
            _ => match self.needs {
                Some(needs) if !scopes.iter().any(|scope| scope == needs) => {
                    let text = format!(r#"error="insufficient_scope", scope="{needs}""#);
                    return refuse(403, &text);
                }
                _ => text_result("done"),
            },
        };
        let hints = json!({"resultType": "complete", "ttlMs": 0, "cacheScope": "private"});
        let hints = hints.as_object().unwrap().clone();
        result.as_object_mut().unwrap().extend(hints);
        request.result(result)
    }

    fn answer(&mut self, request: &Request) -> Response {
        let base = format!("http://{}", request.header("host").unwrap());
        let issuer = format!("{base}/tenant");
        let answer = match request.path.as_str() {
            "/mcp" => return self.mcp(&base, request),
            "/token" => self.token(request),
            "/register" => {
                self.count += 1;
                Response::json(json!({"client_id": format!("c-{}", self.count)}))
            }
            RESOURCE => Response::json(json!({
                "resource": format!("{base}/mcp"),
                "authorization_servers": [issuer],
                "scopes_supported": ["read"],
            })),
            AUTHORITY => Response::json(json!({
                "issuer": issuer,
                "authorization_endpoint": format!("{base}/page?a=b"),
                "token_endpoint": format!("{base}/token"),
                "registration_endpoint": format!("{base}/register"),
                "code_challenge_methods_supported": ["S256"],
                "authorization_response_iss_parameter_supported": true,
            })),
            _ => Response::status(404),
        };
        match self.changes.get(request.path.as_str()) {
            Some(change) => change(serde_json::from_str(&answer.body).unwrap_or_default()),
            None => answer,
        }
    }
}

struct Site {
    http: HttpServer,
    world: Arc<Mutex<World>>,
    pages: Arc<Mutex<Vec<Page>>>,
}

/// What the person does with a page. It gets the good answer.
type Act = Arc<dyn Fn(&Page, String) -> Result<Returned> + Send + Sync>;

/// A person who says yes.
struct Person {
    world: Arc<Mutex<World>>,
    pages: Arc<Mutex<Vec<Page>>>,
    act: Act,
    door: Option<Gate>,
}

impl Browser for Person {
    fn open<'a>(&'a self, page: &'a Page) -> BoxFuture<'a, Result<Returned>> {
        Box::pin(async move {
            self.pages.lock().unwrap().push(page.clone());
            if let Some(door) = &self.door {
                door.pass().await;
            }
            let asked = asked(page);
            let code = {
                let mut world = self.world.lock().unwrap();
                world.count += 1;
                let code = format!("code-{}", world.count);
                let scope = asked.get("scope").cloned().unwrap_or_default();
                let known = (asked["code_challenge"].clone(), scope);
                world.codes.insert(code.clone(), known);
                code
            };
            let mut back = Url::parse(BACK).unwrap();
            back.query_pairs_mut()
                .append_pair("code", &code)
                .append_pair("state", &asked["state"])
                .append_pair("iss", &page.issuer);
            (self.act)(page, back.into())
        })
    }
}

/// The fields in the address of a page.
fn asked(page: &Page) -> HashMap<String, String> {
    let address = Url::parse(&page.address).unwrap();
    address.query_pairs().into_owned().collect()
}

impl Site {
    async fn start(world: World) -> Self {
        let world = Arc::new(Mutex::new(World {
            life: if world.life == 0 { 3600 } else { world.life },
            ..world
        }));
        let known = Arc::clone(&world);
        let http = HttpServer::start(move |request| known.lock().unwrap().answer(request)).await;
        Self {
            http,
            world,
            pages: Arc::default(),
        }
    }

    /// The person does this with each page.
    fn acts(
        &self,
        act: impl Fn(&Page, String) -> Result<Returned> + Send + Sync + 'static,
    ) -> Person {
        Person {
            world: Arc::clone(&self.world),
            pages: Arc::clone(&self.pages),
            act: Arc::new(act),
            door: None,
        }
    }

    fn person(&self) -> Person {
        self.acts(|_, address| Ok(Returned::Address(address)))
    }

    fn builder(&self) -> SignInBuilder {
        SignIn::builder(self.http.url(), client(), self.person())
    }

    fn server(&self, sign_in: impl Into<Arc<SignIn>>) -> McpServer {
        let server = McpServer::http("docs", self.http.url()).credentials(sign_in.into());
        server.build().unwrap()
    }

    fn pages(&self) -> Vec<Page> {
        self.pages.lock().unwrap().clone()
    }

    /// The forms that came to the place for tokens.
    fn forms(&self) -> Vec<HashMap<String, String>> {
        let forms = self.at("/token").into_iter();
        forms
            .map(|request| fields(request.body.as_str().unwrap()))
            .collect()
    }

    fn at(&self, path: &str) -> Vec<Request> {
        let seen = self.http.seen().into_iter();
        seen.filter(|request| request.path == path).collect()
    }

    fn base(&self) -> String {
        self.http.url().trim_end_matches("/mcp").to_owned()
    }

    /// No token is good any more.
    fn end_tokens(&self) {
        self.world.lock().unwrap().tokens.clear();
    }

    fn change(
        &self,
        path: &'static str,
        change: impl Fn(Value) -> Response + Send + Sync + 'static,
    ) {
        let mut world = self.world.lock().unwrap();
        world.changes.insert(path, Arc::new(change));
    }

    /// Sets a field in the JSON answer of a path.
    fn set(&self, path: &'static str, field: &'static str, value: Value) {
        self.change(path, move |mut answer| {
            answer[field] = value.clone();
            Response::json(answer)
        });
    }
}

fn client() -> Client {
    Client::named("A program", BACK)
}

async fn call_as(server: &McpServer, values: &Values) -> Result<String> {
    let result = in_time(server.call_tool("a", JsonMap::new(), values)).await;
    result.map(|contents| text(&contents))
}

async fn call(server: &McpServer) -> Result<String> {
    call_as(server, &Values::new()).await
}

fn needs_sign_in(error: &Error) -> bool {
    matches!(
        error.downcast_ref::<McpError>(),
        Some(McpError::SignInNeeded { .. })
    )
}

/// Makes the token old, so that a refusal is not about a young one.
async fn age(store: &MemoryStore, server: &str) {
    let key = key_of(server);
    let text = store.load(&key).await.unwrap().unwrap();
    let mut saved: Value = serde_json::from_str(&text).unwrap();
    saved["got_at"] = 1.into();
    store.save(&key, &saved.to_string()).await.unwrap();
}

/// The key of the only person at a server.
fn key_of(server: &str) -> String {
    let mut hash = Sha256::new();
    hash.update((server.len() as u64).to_be_bytes());
    hash.update(server);
    let hash = hash.finalize();
    let hash: Vec<String> = hash.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("mcp-owner-{}", hash.concat())
}

#[tokio::test]
async fn the_first_call_signs_the_person_in() {
    for hides_metadata_address in [false, true] {
        let site = Site::start(World {
            hides_metadata_address,
            ..World::default()
        })
        .await;
        let server = site.server(site.builder().build().unwrap());
        assert_eq!(call(&server).await.unwrap(), "done");
        assert_eq!(call(&server).await.unwrap(), "done");
        in_time(server.close()).await;

        let pages = site.pages();
        let [page] = &pages[..] else {
            panic!("not one page: {pages:?}");
        };
        let resource = site.http.url();
        assert_eq!(page.issuer, format!("{}/tenant", site.base()));
        assert_eq!((&page.server, page.person.as_deref()), (&resource, None));
        assert_eq!(page.scopes, ["read"]);
        assert!(
            page.address
                .starts_with(&format!("{}/page?a=b&", site.base()))
        );
        let asked = asked(page);
        for (name, value) in [
            ("response_type", "code"),
            ("redirect_uri", BACK),
            ("code_challenge_method", "S256"),
            ("resource", &resource),
            ("scope", "read"),
            ("client_id", "c-1"),
            ("state", &page.state),
        ] {
            assert_eq!(asked[name], value, "{name}");
        }
        let forms = site.forms();
        let [form] = &forms[..] else {
            panic!("not one token: {forms:?}");
        };
        assert_eq!((&form["resource"], &*form["client_id"]), (&resource, "c-1"));
        let registration = &site.at("/register")[0].body;
        assert_eq!(registration["redirect_uris"], json!([BACK]));
        assert_eq!(registration["application_type"], "native");
        assert_eq!(registration["token_endpoint_auth_method"], "none");
    }
}

/// A restart, a second connection or another process finds the sign-in.
#[tokio::test]
async fn the_store_keeps_the_sign_in() {
    let site = Site::start(World::default()).await;
    let store = Arc::new(MemoryStore::new());
    for _ in 0..2 {
        let builder = site
            .builder()
            .store(Arc::clone(&store) as Arc<dyn TokenStore>);
        let server = site.server(builder.build().unwrap());
        assert_eq!(call(&server).await.unwrap(), "done");
        in_time(server.close()).await;
    }
    assert_eq!(site.pages().len(), 1);
    let sign_in = site.builder().store(store).build().unwrap();
    sign_in.sign_out(&Values::new()).await.unwrap();
    assert_eq!(call(&site.server(sign_in)).await.unwrap(), "done");
    assert_eq!(site.pages().len(), 2);
    // The program is still registered.
    assert_eq!(site.at("/register").len(), 1);
}

#[tokio::test]
async fn an_ended_token_gets_a_new_one_without_the_person() {
    let site = Site::start(World {
        life: 1,
        ..World::default()
    })
    .await;
    let server = site.server(site.builder().build().unwrap());
    assert_eq!(call(&server).await.unwrap(), "done");
    site.world.lock().unwrap().life = 3600;
    site.end_tokens();
    tokio::time::sleep(Duration::from_millis(2100)).await;
    // A refresh token is good one time, so the calls must share one refresh.
    let calls = (0..5).map(|_| call(&server));
    for result in futures_util::future::join_all(calls).await {
        assert_eq!(result.unwrap(), "done");
    }
    in_time(server.close()).await;
    assert_eq!(site.pages().len(), 1);
    let forms = site.forms();
    assert_eq!(forms.len(), 2, "{forms:?}");
    assert_eq!(forms[1]["grant_type"], "refresh_token");
    assert_eq!(forms[1]["resource"], site.http.url());
}

/// The server took the token back before its end.
#[tokio::test]
async fn a_refused_token_gets_a_new_one_without_the_person() {
    let site = Site::start(World::default()).await;
    let store = Arc::new(MemoryStore::new());
    let builder = site
        .builder()
        .store(Arc::clone(&store) as Arc<dyn TokenStore>);
    let server = site.server(builder.build().unwrap());
    call(&server).await.unwrap();
    site.end_tokens();
    age(&store, &site.http.url()).await;
    assert_eq!(call(&server).await.unwrap(), "done");
    assert_eq!((site.pages().len(), site.forms().len()), (1, 2));

    // A new token that is refused at once does not get better with one more.
    site.end_tokens();
    assert_eq!(call(&server).await.unwrap(), "done");
    assert_eq!((site.pages().len(), site.forms().len()), (2, 3));

    // An ended refresh token goes out one time, and then the person signs in.
    site.end_tokens();
    site.world.lock().unwrap().refresh.clear();
    age(&store, &site.http.url()).await;
    assert_eq!(call(&server).await.unwrap(), "done");
    assert_eq!((site.pages().len(), site.forms().len()), (3, 5));
    in_time(server.close()).await;
}

/// Two servers of the program can share a sign-in. The one with the old token must not ask the person again.
#[tokio::test]
async fn a_newer_token_of_another_connection_is_used() {
    let site = Site::start(World::default()).await;
    let sign_in = Arc::new(site.builder().build().unwrap());
    let one = site.server(Arc::clone(&sign_in));
    let two = site.server(sign_in);
    call(&one).await.unwrap();
    call(&two).await.unwrap();
    site.end_tokens();
    let (first, second) = tokio::join!(call(&one), call(&two));
    assert_eq!(
        (first.unwrap(), second.unwrap()),
        ("done".into(), "done".into())
    );
    assert_eq!(site.pages().len(), 2);
    in_time(one.close()).await;
    in_time(two.close()).await;
}

#[tokio::test]
async fn more_rights_come_on_top_of_the_old_ones() {
    let site = Site::start(World {
        needs: Some("write"),
        ..World::default()
    })
    .await;
    let server = site.server(site.builder().scopes(["profile"]).build().unwrap());
    assert_eq!(call(&server).await.unwrap(), "done");
    let scopes: Vec<_> = site.pages().into_iter().map(|page| page.scopes).collect();
    assert_eq!(
        scopes,
        [vec!["read", "profile"], vec!["read", "profile", "write"]]
    );
    in_time(server.close()).await;
}

/// The person may not have the right. A page for each call would not change that.
#[tokio::test]
async fn a_right_that_the_server_does_not_give_is_asked_for_one_time() {
    let site = Site::start(World {
        needs: Some("write"),
        gives: Some("read"),
        ..World::default()
    })
    .await;
    let server = site.server(site.builder().build().unwrap());
    for _ in 0..3 {
        let error = call(&server).await.unwrap_err();
        let cause = error.downcast_ref::<McpError>().unwrap();
        assert!(matches!(cause, McpError::Forbidden { .. }), "{cause:?}");
    }
    assert_eq!(site.pages().len(), 2);
    in_time(server.close()).await;
}

#[derive(Clone)]
struct User(&'static str);

#[tokio::test]
async fn each_person_has_an_own_sign_in() {
    let site = Site::start(World::default()).await;
    let who = |values: &Values| values.get::<User>().map(|user| user.0.to_owned());
    let server = site.server(site.builder().person(who).build().unwrap());
    let run = |name| Values::new().with(User(name));
    let (ada, bob) = (run("ada"), run("bob"));
    let (first, second) = tokio::join!(call_as(&server, &ada), call_as(&server, &bob));
    assert_eq!(
        (first.unwrap(), second.unwrap()),
        ("done".into(), "done".into())
    );
    call_as(&server, &ada).await.unwrap();
    let mut persons: Vec<_> = site.pages().into_iter().map(|page| page.person).collect();
    persons.sort();
    assert_eq!(persons, [Some("ada".to_owned()), Some("bob".to_owned())]);
    for page in site.pages() {
        let user = page.values.get::<User>().unwrap().0;
        assert_eq!(page.person.as_deref(), Some(user));
    }

    let before = site.http.seen().len();
    let error = call(&server).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidAuth);
    assert_eq!(site.http.seen().len(), before);
    in_time(server.close()).await;
}

#[tokio::test]
async fn a_wrong_return_gives_no_token() {
    let (recorder, _guard) = Recorder::start();
    let edits: [fn(&str) -> String; 8] = [
        |address| address.replace("state=", "state=x"),
        |address| address.replace("state=", "other="),
        |address| address.replace("iss=", "iss=x"),
        |address| address.replace("iss=", "other="),
        |address| address.replace("code=", "other="),
        |address| format!("{address}&code=mine"),
        |address| format!("{address}&error=server_error&error_description=secret-text"),
        |_| "https://[".to_owned(),
    ];
    for (number, edit) in edits.into_iter().enumerate() {
        let site = Site::start(World::default()).await;
        let person = site.acts(move |_, address| Ok(Returned::Address(edit(&address))));
        let sign_in = SignIn::builder(site.http.url(), client(), person).build();
        let error = call(&site.server(sign_in.unwrap())).await.unwrap_err();
        assert!(needs_sign_in(&error), "{number}: {error:?}");
        assert_eq!(site.forms().len(), 0, "{number}");
    }
    let log = recorder.warnings().concat();
    assert!(
        log.contains("WrongReturn") && log.contains("Refused"),
        "{log}"
    );
    assert!(
        !log.contains("secret-text") && !log.contains("code-"),
        "{log}"
    );
}

/// A bad server must not send the person or the program to another place.
#[tokio::test]
async fn wrong_metadata_open_no_page() {
    let (recorder, _guard) = Recorder::start();
    for (path, field, value, problem) in [
        (
            RESOURCE,
            "resource",
            json!("https://other.example/mcp"),
            "WrongResource",
        ),
        (
            RESOURCE,
            "authorization_servers",
            json!(["http://a.example"]),
            "UnsafeAddress",
        ),
        (
            AUTHORITY,
            "issuer",
            json!("https://honest.example"),
            "WrongIssuer",
        ),
        (
            AUTHORITY,
            "code_challenge_methods_supported",
            json!(["plain"]),
            "NoPkce",
        ),
        (
            AUTHORITY,
            "code_challenge_methods_supported",
            Value::Null,
            "NoPkce",
        ),
        (
            AUTHORITY,
            "token_endpoint",
            json!("http://a.example/token"),
            "UnsafeAddress",
        ),
        (
            AUTHORITY,
            "authorization_endpoint",
            json!("javascript:a"),
            "UnsafeAddress",
        ),
        (
            AUTHORITY,
            "registration_endpoint",
            Value::Null,
            "NoRegistration",
        ),
        (
            "/register",
            "token_endpoint_auth_method",
            json!("private_key_jwt"),
            "RegistrationRefused",
        ),
    ] {
        let site = Site::start(World::default()).await;
        site.set(path, field, value);
        let server = site.server(site.builder().build().unwrap());
        let error = call(&server).await.unwrap_err();
        assert!(needs_sign_in(&error), "{field}: {error:?}");
        assert_eq!(site.pages().len(), 0, "{field}");
        let log = recorder.warnings().concat();
        assert!(log.contains(problem), "{field}: {log}");
    }
}

#[tokio::test]
async fn a_program_can_trust_only_some_servers() {
    let site = Site::start(World::default()).await;
    let known = [format!("{}/tenant", site.base())];
    for (issuers, is_good) in [
        (&known[..], true),
        (&["https://a.example".to_owned()], false),
    ] {
        let sign_in = site.builder().issuers(issuers).build().unwrap();
        let result = call(&site.server(sign_in)).await;
        assert_eq!(result.is_ok(), is_good, "{issuers:?}");
    }
    let other = Client::registered("https://a.example", "id-1", BACK);
    let sign_in = SignIn::builder(site.http.url(), other, site.person()).build();
    call(&site.server(sign_in.unwrap())).await.unwrap_err();
    assert_eq!(site.pages().len(), 1);
}

#[tokio::test]
async fn a_registered_program_shows_its_secret() {
    let site = Site::start(World::default()).await;
    let issuer = format!("{}/tenant", site.base());
    let start = || Client::registered(&issuer, "id 1", BACK).secret("a:b+c");
    let call_with = async |client: Client| {
        let sign_in = SignIn::builder(site.http.url(), client, site.person()).build();
        call(&site.server(sign_in.unwrap())).await.unwrap();
        site.at("/token").pop().unwrap()
    };

    let request = call_with(start()).await;
    let shown = request.header("authorization").unwrap();
    assert_eq!(
        shown,
        format!("Basic {}", STANDARD.encode("id+1:a%3Ab%2Bc"))
    );
    let form = fields(request.body.as_str().unwrap());
    assert!(!form.contains_key("client_secret") && !form.contains_key("client_id"));

    let proofs = json!(["client_secret_post"]);
    site.set(AUTHORITY, "token_endpoint_auth_methods_supported", proofs);
    let request = call_with(start()).await;
    assert_eq!(request.header("authorization"), None);
    let form = fields(request.body.as_str().unwrap());
    assert_eq!(
        (&*form["client_id"], &*form["client_secret"]),
        ("id 1", "a:b+c")
    );
    assert_eq!(site.at("/register").len(), 0);
}

#[tokio::test]
async fn a_description_is_better_than_a_registration() {
    let site = Site::start(World::default()).await;
    let address = "https://program.example/client.json";
    let sign_in = || {
        let client = client().described_at(address);
        let sign_in = SignIn::builder(site.http.url(), client, site.person());
        site.server(sign_in.build().unwrap())
    };
    call(&sign_in()).await.unwrap();
    // The server does not know this way.
    assert_eq!(asked(&site.pages()[0])["client_id"], "c-1");
    site.set(
        AUTHORITY,
        "client_id_metadata_document_supported",
        true.into(),
    );
    call(&sign_in()).await.unwrap();
    assert_eq!(asked(&site.pages()[1])["client_id"], address);
    assert_eq!(site.at("/register").len(), 1);

    let client = client().without_registration();
    let sign_in = SignIn::builder(site.http.url(), client, site.person()).build();
    call(&site.server(sign_in.unwrap())).await.unwrap_err();
    assert_eq!(site.pages().len(), 2);
}

#[tokio::test]
async fn a_person_can_say_no() {
    let site = Site::start(World::default()).await;
    let store: Arc<dyn TokenStore> = Arc::new(MemoryStore::new());
    let denied = |page: &Page, _| {
        let back = format!(
            "/callback?error=access_denied&state={}&iss={}",
            page.state, page.issuer
        );
        Ok(Returned::Address(back))
    };
    let failed = |_: &Page, _| Err(Error::new(ErrorKind::Other, "no screen"));
    for person in [
        site.acts(|_, _| Ok(Returned::Cancelled)),
        site.acts(denied),
        site.acts(failed),
    ] {
        let sign_in = SignIn::builder(site.http.url(), client(), person);
        let sign_in = sign_in.store(Arc::clone(&store)).build().unwrap();
        let error = call(&site.server(sign_in)).await.unwrap_err();
        assert!(needs_sign_in(&error), "{error:?}");
    }
    assert_eq!(site.forms().len(), 0);
    // A server that forgot the program shows an error page, and the person closes it. So a used registration goes away.
    assert_eq!(site.at("/register").len(), 2);
}

/// The person closes the page. The refresh token that the server refused must not go out with each later call.
#[tokio::test]
async fn an_ended_refresh_token_goes_out_one_time() {
    let site = Site::start(World::default()).await;
    let store = Arc::new(MemoryStore::new());
    let shared = || Arc::clone(&store) as Arc<dyn TokenStore>;
    let first = site.builder().store(shared()).build().unwrap();
    call(&site.server(first)).await.unwrap();
    site.end_tokens();
    site.world.lock().unwrap().refresh.clear();
    age(&store, &site.http.url()).await;
    let nobody = site.acts(|_, _| Ok(Returned::Cancelled));
    let sign_in = SignIn::builder(site.http.url(), client(), nobody);
    let server = site.server(sign_in.store(shared()).build().unwrap());
    for _ in 0..2 {
        let error = call(&server).await.unwrap_err();
        assert!(needs_sign_in(&error), "{error:?}");
    }
    let forms = site.forms();
    let sent = forms.iter().map(|form| form["grant_type"].as_str());
    assert_eq!(
        sent.collect::<Vec<_>>(),
        ["authorization_code", "refresh_token"]
    );
}

/// The protocol of 2025-03-26: the server is its own authorization server.
#[tokio::test]
async fn a_server_without_metadata_signs_in_itself() {
    let site = Site::start(World::default()).await;
    let base = site.base();
    let issuer = base.clone();
    site.change(RESOURCE, |_| Response::status(404));
    site.change("/.well-known/oauth-authorization-server", move |_| {
        Response::json(json!({
            "issuer": format!("{issuer}/"),
            "authorization_endpoint": format!("{issuer}/page"),
            "token_endpoint": format!("{issuer}/token"),
            "registration_endpoint": format!("{issuer}/register"),
            "code_challenge_methods_supported": ["S256"],
            "scopes_supported": ["offline_access"],
        }))
    });
    let server = site.server(site.builder().scopes(["all"]).build().unwrap());
    assert_eq!(call(&server).await.unwrap(), "done");
    let page = &site.pages()[0];
    assert_eq!(page.issuer, format!("{base}/"));
    let asked = asked(page);
    assert_eq!(
        (&*asked["scope"], &*asked["prompt"]),
        ("all offline_access", "consent")
    );
    assert_eq!(asked["resource"], site.http.url());
    in_time(server.close()).await;
}

/// A failure is not the same as no metadata. The person must not sign in at another place because of it.
#[tokio::test]
async fn a_failure_of_the_server_does_not_change_the_way() {
    let (recorder, _guard) = Recorder::start();
    let site = Site::start(World::default()).await;
    site.change(RESOURCE, |_| Response::status(503));
    let server = site.server(site.builder().build().unwrap());
    call(&server).await.unwrap_err();
    assert_eq!(site.pages().len(), 0);
    assert_eq!(site.at(AUTHORITY).len(), 0);
    let log = recorder.warnings().concat();
    assert!(log.contains("Unavailable"), "{log}");
}

/// The way to a new token can be closed for a moment. The sign-in must not get lost.
#[tokio::test]
async fn a_failed_refresh_can_come_again() {
    let site = Site::start(World {
        life: 1,
        ..World::default()
    })
    .await;
    let server = site.server(site.builder().build().unwrap());
    call(&server).await.unwrap();
    site.world.lock().unwrap().life = 3600;
    tokio::time::sleep(Duration::from_millis(2100)).await;
    site.change("/token", |_| Response::status(503));
    // The world gives a token that nobody gets, so the old refresh token stays good here.
    let refresh = site.world.lock().unwrap().refresh.clone();
    let error = call(&server).await.unwrap_err();
    let problem = error.downcast_ref::<SignInProblem>();
    assert_eq!(problem, Some(&SignInProblem::Unavailable));
    {
        let mut world = site.world.lock().unwrap();
        world.changes.clear();
        world.refresh = refresh;
    }
    assert_eq!(call(&server).await.unwrap(), "done");
    assert_eq!(site.pages().len(), 1);
    in_time(server.close()).await;
}

/// A store that stops at a door before it saves.
struct SlowStore {
    values: MemoryStore,
    door: Mutex<Option<Gate>>,
}

impl TokenStore for SlowStore {
    fn load<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<String>>> {
        self.values.load(key)
    }

    fn save<'a>(&'a self, key: &'a str, value: &'a str) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let door = self.door.lock().unwrap().take();
            if let Some(door) = door {
                door.pass().await;
            }
            self.values.save(key, value).await
        })
    }

    fn remove<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<()>> {
        self.values.remove(key)
    }
}

/// The server took the refresh token already, so the new one must reach the store.
#[tokio::test]
async fn a_stopped_call_does_not_lose_the_new_token() {
    let site = Site::start(World {
        life: 1,
        ..World::default()
    })
    .await;
    let store = Arc::new(SlowStore {
        values: MemoryStore::new(),
        door: Mutex::default(),
    });
    let builder = site
        .builder()
        .store(Arc::clone(&store) as Arc<dyn TokenStore>);
    let server = Arc::new(site.server(builder.build().unwrap()));
    call(&server).await.unwrap();
    site.world.lock().unwrap().life = 3600;
    site.end_tokens();
    tokio::time::sleep(Duration::from_millis(2100)).await;

    let door = Gate::new();
    *store.door.lock().unwrap() = Some(door.clone());
    let stopped = Arc::clone(&server);
    let work = tokio::spawn(async move { call(&stopped).await });
    door.arrival().await;
    work.abort();
    work.await.unwrap_err();
    let next = tokio::spawn(async move { call(&server).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    door.open();
    assert_eq!(next.await.unwrap().unwrap(), "done");
    assert_eq!((site.pages().len(), site.forms().len()), (1, 2));
}

/// Another call of the same person has a good token and does not wait for the page.
#[tokio::test]
async fn a_good_token_does_not_wait_for_a_page() {
    let site = Site::start(World::default()).await;
    let store: Arc<dyn TokenStore> = Arc::new(MemoryStore::new());
    let first = site.builder().store(Arc::clone(&store)).build().unwrap();
    call(&site.server(first)).await.unwrap();

    site.world.lock().unwrap().needs = Some("write");
    let door = Gate::new();
    let person = Person {
        door: Some(door.clone()),
        ..site.person()
    };
    let sign_in = SignIn::builder(site.http.url(), client(), person).store(store);
    let server = Arc::new(site.server(sign_in.build().unwrap()));
    let waiting = Arc::clone(&server);
    let work = tokio::spawn(async move { call(&waiting).await });
    door.arrival().await;
    site.world.lock().unwrap().needs = None;
    assert_eq!(call(&server).await.unwrap(), "done");
    door.open();
    assert_eq!(work.await.unwrap().unwrap(), "done");
}

/// All secrets that went through a site: tokens, codes, the secret of the program and the proofs.
fn secrets(site: &Site) -> Vec<String> {
    let mut secrets = vec!["program-secret".to_owned()];
    for form in site.forms() {
        for name in ["code", "code_verifier", "refresh_token"] {
            secrets.extend(form.get(name).cloned());
        }
    }
    secrets.extend(site.pages().into_iter().map(|page| page.state));
    let world = site.world.lock().unwrap();
    secrets.extend(world.tokens.keys().cloned());
    secrets.extend(world.refresh.keys().cloned());
    secrets
}

fn assert_no_secret(secrets: &[String], place: &str, text: &str) {
    assert!(secrets.len() >= 5, "{secrets:?}");
    for secret in secrets {
        assert!(!text.contains(secret), "{place}: {secret}: {text}");
    }
}

fn with_secret(site: &Site) -> SignInBuilder {
    let issuer = format!("{}/tenant", site.base());
    let client = Client::registered(issuer, "id-1", BACK).secret("program-secret");
    SignIn::builder(site.http.url(), client, site.person())
}

/// A sign-in, a call, a new token and a call again.
#[tokio::test]
async fn no_secret_of_a_sign_in_is_in_the_log() {
    let (recorder, _guard) = Recorder::start();
    let site = Site::start(World {
        life: 1,
        ..World::default()
    })
    .await;
    let sign_in = with_secret(&site).build().unwrap();
    let server = McpServer::http("docs", site.http.url()).credentials(Arc::new(sign_in));
    let server = server.traces_sensitive_data(true).build().unwrap();
    call(&server).await.unwrap();
    tokio::time::sleep(Duration::from_millis(2100)).await;
    call(&server).await.unwrap();
    assert_eq!(site.forms().len(), 2);
    in_time(server.close()).await;
    assert_no_secret(&secrets(&site), "log", &recorder.everything());
}

/// The authorization server repeats what it got, in each way that ends the sign-in.
#[tokio::test]
async fn no_secret_of_a_sign_in_is_in_an_error() {
    for status in [200, 400, 401, 500] {
        let (recorder, _guard) = Recorder::start();
        let site = Site::start(World {
            life: 1,
            ..World::default()
        })
        .await;
        let sign_in = Arc::new(with_secret(&site).build().unwrap());
        let server = McpServer::http("docs", site.http.url());
        let server = server
            .credentials(Arc::clone(&sign_in) as _)
            .build()
            .unwrap();
        call(&server).await.unwrap();
        tokio::time::sleep(Duration::from_millis(2100)).await;
        let before = secrets(&site);
        let known = before.join(" ");
        site.change("/token", move |_| {
            let mut response = Response::json(json!({"error": known, "error_description": known}));
            response.status = status;
            response
        });
        site.end_tokens();
        let error = call(&server).await.unwrap_err();
        let text = format!("{error} {error:?} {}", recorder.everything());
        assert_no_secret(&before, "error", &text);
        assert_no_secret(&secrets(&site), "error", &text);
        in_time(server.close()).await;
    }
}

#[tokio::test]
async fn no_secret_of_a_sign_in_is_in_a_debug_text() {
    let site = Site::start(World::default()).await;
    let store = Arc::new(MemoryStore::new());
    let builder = with_secret(&site).store(Arc::clone(&store) as Arc<dyn TokenStore>);
    let before = format!("{builder:?}");
    let sign_in = Arc::new(builder.build().unwrap());
    let server = McpServer::http("docs", site.http.url());
    let server = server
        .credentials(Arc::clone(&sign_in) as _)
        .build()
        .unwrap();
    call(&server).await.unwrap();
    let returned = Returned::Address(format!("/callback?code={}", site.forms()[0]["code"]));
    let headers = sign_in.headers(&Values::new()).await.unwrap();
    assert!(headers.headers.contains_key("authorization"));
    let refusal = Refusal::sign_in(None).of(headers.headers.clone());
    let pages = site.pages();
    let parts =
        format!("{sign_in:?} {server:?} {store:?} {returned:?} {headers:?} {refusal:?} {pages:?}");
    assert_no_secret(&secrets(&site), "debug", &format!("{before} {parts}"));
}

#[test]
fn a_wrong_setting_is_an_error_at_once() {
    let person = |_: Page| async { Ok(Returned::Cancelled) };
    let build = |server: &str, client: Client| {
        let sign_in = SignIn::builder(server, client, person).build();
        sign_in.map(|_| ()).map_err(|error| error.kind())
    };
    let good = "https://mcp.example.com/mcp";
    assert!(build(good, client()).is_ok());
    assert!(build(good, Client::named("a", "https://program.example/back")).is_ok());
    build("mcp.example.com", client()).unwrap_err();
    build("ftp://mcp.example.com", client()).unwrap_err();
    for redirect in [
        "http://program.example/back",
        "program:/back",
        "https://a.example/#b",
        "",
    ] {
        build(good, Client::named("a", redirect)).unwrap_err();
    }
    for address in ["http://a.example/c", "https://a.example", "c.json"] {
        build(good, client().described_at(address)).unwrap_err();
    }
}
