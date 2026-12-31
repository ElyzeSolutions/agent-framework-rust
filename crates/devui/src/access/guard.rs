//! Looks at each request before a route does.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse as _, Response};
use http::header::{self, HeaderMap, HeaderName, HeaderValue};
use http::uri::Authority;
use http::{Method, StatusCode, Uri};

use super::Access;
use super::host::{hostname, is_own_computer};
use crate::Refusal;

const NO_FRAMES: &str = "frame-ancestors 'none'";

/// Forbids that another site shows an answer in a frame. Such a site could let a person click on things that they do not see.
pub(crate) async fn frame(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    let policies = headers.get_all(header::CONTENT_SECURITY_POLICY);
    // A browser follows all policies, so the one of a route stays.
    if !policies.iter().any(|policy| policy == NO_FRAMES) {
        let policy = HeaderValue::from_static(NO_FRAMES);
        headers.append(header::CONTENT_SECURITY_POLICY, policy);
    }
    let deny = HeaderValue::from_static("DENY");
    headers.insert(header::X_FRAME_OPTIONS, deny);
    response
}

/// Checks the caller, the address, the page and the token of a request, in this order.
pub(crate) async fn guard(
    State(access): State<Arc<Access>>,
    request: Request,
    next: Next,
) -> Response {
    let origin = allowed_origin(&access, request.headers());
    let asked = request.headers().get(header::ACCESS_CONTROL_REQUEST_METHOD);
    let is_preflight = request.method() == Method::OPTIONS && asked.is_some();
    let checked = check_caller(&access, &request)
        .and_then(|()| check_host(&access, &request))
        .and_then(|()| check_page(&access, &request))
        .and_then(|()| {
            if is_preflight {
                Ok(())
            } else {
                check_token(&access, &request)
            }
        });
    let mut response = match checked {
        Err(refusal) => refuse(&refusal),
        Ok(()) if is_preflight => preflight(origin.is_some(), request.headers()),
        Ok(()) => next.run(request).await,
    };
    if let Some(origin) = origin {
        let headers = response.headers_mut();
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        headers.append(header::VARY, HeaderValue::from_static("origin"));
    }
    response
}

fn refuse(refusal: &Refusal) -> Response {
    let mut response = refusal.clone().into_response();
    if refusal.status == StatusCode::UNAUTHORIZED {
        let how = HeaderValue::from_static("Bearer");
        response.headers_mut().insert(header::WWW_AUTHENTICATE, how);
    }
    response
}

fn text(value: &HeaderValue) -> &str {
    value.to_str().unwrap_or("?")
}

/// The routes can be in a server of the program that listens for other computers too.
fn check_caller(access: &Access, request: &Request) -> Result<(), Refusal> {
    let caller = request.extensions().get::<ConnectInfo<SocketAddr>>();
    let is_far = caller.is_some_and(|caller| !caller.0.ip().to_canonical().is_loopback());
    if access.is_own_computer() && is_far {
        let message = "DevUI answers only programs on its own computer.";
        let code = Some("remote_caller");
        let status = StatusCode::FORBIDDEN;
        return Err(Refusal::error(status, message, "permission_denied", code));
    }
    Ok(())
}

/// A page can give its own name the address 127.0.0.1 and then read each answer. The `Host` header still has the name of the page.
fn check_host(access: &Access, request: &Request) -> Result<(), Refusal> {
    if !access.is_own_computer() {
        return Ok(());
    }
    let named = request.headers().get_all(header::HOST).iter().map(text);
    let named = named.chain(request.uri().authority().map(Authority::as_str));
    for host in named.filter(|host| !host.trim().is_empty()) {
        if !is_own_computer(&hostname(host)) {
            let message = format!(
                "Invalid Host header '{host}'. DevUI is bound to a loopback interface and only accepts requests addressed to it."
            );
            let code = Some("host_not_allowed");
            let status = StatusCode::BAD_REQUEST;
            return Err(Refusal::error(status, &message, "invalid_host", code));
        }
    }
    Ok(())
}

/// A page of another site can send a request without reading the answer. Such a request must not change anything.
fn check_page(access: &Access, request: &Request) -> Result<(), Refusal> {
    let is_reading = [Method::GET, Method::HEAD, Method::OPTIONS, Method::TRACE];
    if is_reading.contains(request.method()) {
        return Ok(());
    }
    let headers = request.headers();
    let mut origins = headers.get_all(header::ORIGIN).iter();
    let (origin, second) = (origins.next(), origins.next());
    let is_known = |origin: &HeaderValue| {
        is_same_page(access, request, text(origin)) || is_listed(access, text(origin))
    };
    let is_from_list = origin.is_some_and(|origin| is_listed(access, text(origin)));
    let is_cross_site = headers
        .get("sec-fetch-site")
        .is_some_and(|site| text(site).trim().eq_ignore_ascii_case("cross-site"));
    if second.is_some()
        || origin.is_some_and(|one| !is_known(one))
        || (is_cross_site && !is_from_list)
    {
        let message = "A page of another site cannot use DevUI.";
        let code = Some("cross_site_request");
        let status = StatusCode::FORBIDDEN;
        return Err(Refusal::error(status, message, "permission_denied", code));
    }
    Ok(())
}

fn is_listed(access: &Access, origin: &str) -> bool {
    let mut listed = access.origins().iter();
    listed.any(|one| one == "*" || one.trim_end_matches('/').eq_ignore_ascii_case(origin))
}

/// The page comes from this server.
fn is_same_page(access: &Access, request: &Request, origin: &str) -> bool {
    let Ok(origin) = origin.parse::<Uri>() else {
        return false;
    };
    let scheme = origin.scheme_str().unwrap_or_default();
    // In front of a server for other computers a proxy speaks HTTPS, and the server does not see it.
    if scheme != "http" && (scheme != "https" || access.is_own_computer()) {
        return false;
    }
    if !matches!(origin.path(), "" | "/") || origin.query().is_some() {
        return false;
    }
    let host = request.headers().get(header::HOST).map(text);
    let host = host.or_else(|| request.uri().authority().map(Authority::as_str));
    let port = |port: Option<u16>| port.unwrap_or(if scheme == "https" { 443 } else { 80 });
    let page = origin.authority();
    let server = host.and_then(|host| host.parse::<Authority>().ok());
    page.zip(server).is_some_and(|(page, server)| {
        let is_plain = !page.as_str().contains('@');
        let same_host = page.host().eq_ignore_ascii_case(server.host());
        is_plain && same_host && port(page.port_u16()) == port(server.port_u16())
    })
}

/// The parts that a browser loads before a person can type the token.
fn is_open(path: &str) -> bool {
    matches!(path, "/health" | "/" | "/devui")
        || path == "/assets"
        || path.starts_with("/assets/")
        || path.starts_with("/devui/")
        || path == "/agentframework.svg"
}

fn check_token(access: &Access, request: &Request) -> Result<(), Refusal> {
    if access.token().is_none() || is_open(request.uri().path()) {
        return Ok(());
    }
    let given = request.headers().get(header::AUTHORIZATION).map(text);
    let given = given.and_then(|given| {
        let (scheme, token) = given.split_once(' ')?;
        scheme.eq_ignore_ascii_case("bearer").then(|| token.trim())
    });
    let (message, code) = match given {
        Some(token) if access.is_token(token) => return Ok(()),
        Some(_) => ("Invalid authentication token", "invalid_token"),
        None => (
            "Missing or invalid Authorization header. Expected: Authorization: Bearer <token>",
            "missing_token",
        ),
    };
    Err(Refusal::error(
        StatusCode::UNAUTHORIZED,
        message,
        "authentication_error",
        Some(code),
    ))
}

fn allowed_origin(access: &Access, headers: &HeaderMap) -> Option<HeaderValue> {
    let origin = headers.get(header::ORIGIN)?;
    is_listed(access, text(origin)).then(|| origin.clone())
}

/// The answer to the question of a browser before it sends a request of another page.
fn preflight(is_allowed: bool, asked: &HeaderMap) -> Response {
    if !is_allowed {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    let headers = response.headers_mut();
    let mut copy = |from: HeaderName, to: HeaderName| {
        if let Some(value) = asked.get(from) {
            headers.insert(to, value.clone());
        }
    };
    copy(
        header::ACCESS_CONTROL_REQUEST_METHOD,
        header::ACCESS_CONTROL_ALLOW_METHODS,
    );
    copy(
        header::ACCESS_CONTROL_REQUEST_HEADERS,
        header::ACCESS_CONTROL_ALLOW_HEADERS,
    );
    let age = HeaderValue::from_static("600");
    headers.insert(header::ACCESS_CONTROL_MAX_AGE, age);
    response
}
