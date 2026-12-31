//! One screen in front of several servers: what goes to them, and what does not.

use agent_framework_core::Environment;
use agent_framework_devui::access::SignIn;
use agent_framework_devui::{Backend, Gather};
use agent_framework_testkit::{FakeTransport, HttpReply};
use axum::Router;
use axum::body::Body;
use http::StatusCode;
use serde_json::{Value, json};

use crate::site::{Reply, request, send};

fn server() -> FakeTransport {
    FakeTransport::new().otherwise(HttpReply::json(&json!({ "ok": true })))
}

fn backend(name: &str, server: &FakeTransport) -> Backend {
    Backend::with_transport(name, server.clone()).unwrap()
}

fn router(gather: Gather) -> Router {
    let gather = gather.environment(Environment::empty());
    gather.build().unwrap().router()
}

fn open(gather: Gather) -> Router {
    router(gather.sign_in(SignIn::Off))
}

async fn get(router: &Router, path: &str) -> Reply {
    let request = request("GET", path).body(Body::empty()).unwrap();
    send(router, request).await
}

async fn run(router: &Router, entity: &str) -> Reply {
    let order = json!({ "metadata": { "entity_id": entity }, "input": "hello" });
    let request = request("POST", "/v1/responses").header("content-type", "application/json");
    send(router, request.body(order.to_string().into()).unwrap()).await
}

/// The token of the screen, the cookies of the browser and the token of another server stay here.
#[tokio::test]
async fn a_server_gets_only_its_own_token() {
    let (first, second) = (server(), server());
    let gather = Gather::new().token("front-token");
    let gather = gather.backend(backend("first", &first).token("first-token"));
    let router = router(gather.backend(backend("second", &second)));
    for name in ["first", "second"] {
        let request = request("GET", &format!("/v1/entities/{name}/agent/info"))
            .header("authorization", "Bearer front-token")
            .header("cookie", "session=abc")
            .header("connection", "x-private")
            .header("x-private", "1")
            .header("x-other", "2");
        let reply = send(&router, request.body(Body::empty()).unwrap()).await;
        assert_eq!(reply.status, 200, "{}", reply.text);
    }
    let headers = |server: &FakeTransport| server.sent()[0].headers.clone();
    assert_eq!(headers(&first)["authorization"], "Bearer first-token");
    assert!(!headers(&second).contains_key("authorization"));
    for headers in [headers(&first), headers(&second)] {
        assert_eq!(headers["x-other"], "2");
        for name in ["cookie", "x-private", "connection"] {
            assert!(!headers.contains_key(name), "{name}");
        }
    }
    assert_eq!(get(&router, "/v1/entities").await.status, 401);
}

#[tokio::test]
async fn a_path_never_leaves_the_interface_of_a_server() {
    let server = server();
    let router = open(Gather::new().backend(backend("first", &server)));
    for path in [
        "/v1/entities/first/../../admin",
        "/v1/entities/first/%2e%2e/%2E%2E/admin",
        "/v1/entities/first/..%2f..%2fadmin",
        "/v1/conversations/..%2F..%2Fadmin",
        "/v1/conversations/%2e%2e/admin",
    ] {
        let reply = get(&router, path).await;
        assert_eq!(reply.status, 400, "{path}");
    }
    assert!(server.sent().is_empty(), "{:?}", server.paths());
}

/// `team` and `team/blue` are two servers. The longer name counts.
#[tokio::test]
async fn the_longest_name_of_a_server_counts() {
    let (team, blue) = (server(), server());
    let gather = Gather::new().backend(backend("team", &team));
    let router = open(gather.backend(backend("team/blue", &blue)));
    assert_eq!(run(&router, "team/blue/agent").await.status, 200);
    assert_eq!(run(&router, "team/agent").await.status, 200);
    let entity = |server: &FakeTransport| server.bodies()[0]["metadata"]["entity_id"].clone();
    assert_eq!(entity(&blue), "agent");
    assert_eq!(entity(&team), "agent");
    assert_eq!(run(&router, "teams/agent").await.status, 404);
    assert_eq!((team.sent().len(), blue.sent().len()), (1, 1));
}

#[tokio::test]
async fn a_server_that_is_away_does_not_hide_the_others() {
    let list = json!({ "entities": [{ "id": "agent", "type": "agent" }, "wrong", 3] });
    let good = FakeTransport::new().otherwise(HttpReply::json(&list));
    let status = StatusCode::INTERNAL_SERVER_ERROR;
    let away = FakeTransport::new().otherwise(HttpReply::status(status, "no"));
    let strange = FakeTransport::new().otherwise(HttpReply::json(&json!([1])));
    let gather = Gather::new().backend(backend("away", &away));
    let gather = gather.backend(backend("strange", &strange));
    let router = open(gather.backend(backend("good", &good)));
    let all = get(&router, "/v1/entities").await.json();
    let ids: Vec<&Value> = all["entities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| &one["id"])
        .collect();
    assert_eq!(ids, ["good/agent"]);
}
