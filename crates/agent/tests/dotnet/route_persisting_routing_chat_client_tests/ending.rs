//! What the client knows about its routes, and who closes them.

use super::*;

#[test]
fn get_service_no_run_context_forwards_to_default_route_client() {
    let client = routes(&["a", "b"]).default_route("b").build().unwrap();
    assert_eq!(provider(client.default_client()), Some("provider-b"));
}

#[test]
fn get_service_removed_default_route_returns_null() {
    let client = built(&["a"]).to_builder().without_route("a");
    assert!(client.build().unwrap().default_client().is_none());
}

#[test]
fn get_service_empty_routes_returns_null() {
    let client = built(&[]);
    assert!(client.default_client().is_none());
    assert_eq!(client.info().provider, "");
}

#[test]
fn get_service_empty_routes_can_create_agent() {
    assert!(ChatAgent::builder(built(&[])).build().is_ok());
}

#[test]
fn get_service_within_run_forwards_to_active_route_client_async() {
    let (client, session) = (built(&["a", "b"]), Session::new());
    client.set_active_route(&session, "b").unwrap();
    let active = client.active_client(&session).unwrap();
    assert_eq!(provider(Some(active)), Some("provider-b"));
}

#[tokio::test]
async fn dispose_owns_inner_clients_disposes_route_clients() {
    let (a, b) = (Named::new("a"), Named::new("b"));
    let client = SessionRoutes::builder().route("a", a.clone());
    let client = client.route("b", b.clone()).owns_clients(true);
    client.build().unwrap().close().await.unwrap();
    assert_eq!((a.closed(), b.closed()), (1, 1));
}

#[tokio::test]
async fn dispose_by_default_does_not_dispose_route_clients() {
    let a = Named::new("a");
    let client = SessionRoutes::builder().route("a", a.clone());
    client.build().unwrap().close().await.unwrap();
    assert_eq!(a.closed(), 0);
}

#[tokio::test]
async fn dispose_owns_inner_clients_disposes_only_currently_registered_clients() {
    let (removed, replacement) = (Named::new("removed"), Named::new("replacement"));
    let client = SessionRoutes::builder().route("a", removed.clone());
    let client = client.owns_clients(true).build().unwrap();
    let client = client.to_builder().route("a", replacement.clone());
    client.build().unwrap().close().await.unwrap();
    assert_eq!((removed.closed(), replacement.closed()), (0, 1));
}

#[tokio::test]
async fn dispose_owns_inner_clients_disposes_aliased_client_once() {
    let inner = Named::new("inner");
    let shared: Arc<dyn ChatClient> = Arc::new(inner.clone());
    let client = SessionRoutes::builder().shared_route("a", Arc::clone(&shared));
    let client = client.shared_route("alias", shared).owns_clients(true);
    client.build().unwrap().close().await.unwrap();
    assert_eq!(inner.closed(), 1);
}

#[tokio::test]
async fn dispose_called_multiple_times_disposes_inner_client_once() {
    let inner = Named::new("inner");
    let client = SessionRoutes::builder().route("a", inner.clone());
    let client = client.owns_clients(true).build().unwrap();
    client.close().await.unwrap();
    client.clone().close().await.unwrap();
    assert_eq!(inner.closed(), 1);
}
