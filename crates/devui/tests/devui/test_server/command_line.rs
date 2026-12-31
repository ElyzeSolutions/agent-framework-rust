//! The program `devui`.

use agent_framework_core::Environment;
use agent_framework_devui::cli::{HELP, Options, Order, parse, server};

fn options(words: &[&str]) -> Options {
    let words = words.iter().map(|word| (*word).to_owned());
    match parse(words).unwrap() {
        Order::Serve(options) => *options,
        other => panic!("{other:?}"),
    }
}

/// Starts the program up to the moment when it would listen.
fn start(words: &[&str], variables: &[(&str, &str)]) -> Result<(String, Option<String>), String> {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path().to_str().unwrap();
    let mut all = vec![folder, "--no-open", "--headless"];
    all.extend(words);
    let mut environment = Environment::empty();
    for (name, value) in variables {
        environment = environment.with(*name, *value);
    }
    let server = server(&options(&all), environment).map_err(|error| error.to_string())?;
    let token = server.token().map(|token| token.expose().to_owned());
    Ok((server.address(), token))
}

#[test]
fn test_cli_enables_auth_by_default_and_supports_loopback_no_auth_optout() {
    assert!(options(&[]).has_sign_in);
    assert!(!options(&["--no-auth"]).has_sign_in);
    assert!(HELP.contains("loopback-only"));
    assert!(HELP.contains("Non-loopback hosts require auth"));
}

#[test]
fn test_cli_allows_loopback_no_auth_without_binding_socket() {
    let started = start(&["--no-auth"], &[]).unwrap();
    assert_eq!(started, ("http://127.0.0.1:8080".to_owned(), None));
}

#[test]
fn test_cli_rejects_non_loopback_no_auth_before_binding_socket() {
    let error = start(&["--host", "0.0.0.0", "--no-auth"], &[]).unwrap_err();
    assert!(
        error.contains("authentication cannot be disabled"),
        "{error}"
    );
}

#[test]
fn test_cli_rejects_non_loopback_without_explicit_token_before_binding_socket() {
    let error = start(&["--host", "0.0.0.0"], &[]).unwrap_err();
    assert!(error.contains("DEVUI_AUTH_TOKEN or auth_token"), "{error}");
}

#[test]
fn test_cli_allows_non_loopback_with_auth_token_without_binding_socket() {
    let words = ["--host", "0.0.0.0", "--auth-token", "s3cret"];
    let (address, token) = start(&words, &[]).unwrap();
    assert_eq!(address, "http://localhost:8080");
    assert_eq!(token.as_deref(), Some("s3cret"));
}

#[test]
fn test_cli_allows_non_loopback_with_env_token_without_binding_socket() {
    let variables = [("DEVUI_AUTH_TOKEN", "env-s3cret")];
    let (address, token) = start(&["--host", "0.0.0.0"], &variables).unwrap();
    assert_eq!(address, "http://localhost:8080");
    assert_eq!(token.as_deref(), Some("env-s3cret"));
}
