//! What a log line says about an error, with the switch for private data off and on.

use std::error::Error as StdError;
use std::{fmt, io};

use agent_framework_core::telemetry::{Telemetry, log_private, log_text};
use agent_framework_core::types::{Error, ErrorKind, ServiceFacts};
use agent_framework_core::{Environment, Settings};
use agent_framework_transport::{ServiceError, TransportError, TransportErrorKind};
use http::{HeaderMap, HeaderValue, StatusCode};

const PRIVATE: &str = "the diagnosis of a person";

fn telemetry(is_sensitive: bool) -> Telemetry {
    let value = is_sensitive.to_string();
    let environment = Environment::empty().with("ENABLE_SENSITIVE_DATA", value);
    Telemetry::new(&Settings::new("").with_environment(environment)).unwrap()
}

/// The text with the switch off. With the switch on, the text of the error must follow, and nothing else changes.
fn told<E: StdError + 'static>(error: &E) -> String {
    let hidden = telemetry(false).log_text(error).to_string();
    let shown = telemetry(true).log_text(error).to_string();
    assert_eq!(shown, format!("{hidden}: {error}"));
    assert!(!hidden.contains(PRIVATE), "{hidden}");
    hidden
}

#[test]
fn an_error_has_only_its_kind() {
    assert_eq!(told(&Error::new(ErrorKind::Storage, PRIVATE)), "Storage");
    assert_eq!(told(&io::Error::other(PRIVATE)), "Other");
    let missing = io::Error::new(io::ErrorKind::NotFound, PRIVATE);
    assert_eq!(told(&missing), "NotFound");
}

#[test]
fn a_wrong_json_has_its_place_and_not_its_content() {
    let text = format!("{{\"a\":\n\"{PRIVATE}\" x");
    let error = serde_json::from_str::<serde_json::Value>(&text).unwrap_err();
    assert_eq!(told(&error), "Syntax error in JSON at 2:29");
    let wrong = serde_json::from_str::<bool>(&format!("\"{PRIVATE}\"")).unwrap_err();
    assert!(wrong.to_string().contains(PRIVATE));
    assert_eq!(told(&wrong), "Data error in JSON at 1:27");
}

#[test]
fn the_kind_of_the_cause_follows() {
    let cause = io::Error::new(io::ErrorKind::PermissionDenied, PRIVATE);
    let error = Error::new(ErrorKind::Storage, PRIVATE).with_source(cause);
    assert_eq!(told(&error), "Storage caused by PermissionDenied");
    let cause = TransportError::new(TransportErrorKind::TimedOut, PRIVATE);
    let error = Error::new(ErrorKind::ChatClient, PRIVATE).with_source(cause);
    assert_eq!(told(&error), "ChatClient caused by TimedOut");
    // The same word two times says nothing new.
    let cause = Error::new(ErrorKind::Storage, PRIVATE);
    assert_eq!(
        told(&Error::new(ErrorKind::Storage, PRIVATE).with_source(cause)),
        "Storage"
    );
}

#[derive(Debug)]
struct OwnError(Option<io::Error>);

impl fmt::Display for OwnError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(PRIVATE)
    }
}

impl StdError for OwnError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        self.0.as_ref().map(|error| error as _)
    }
}

#[test]
fn an_error_of_another_crate_has_the_name_of_its_type() {
    assert_eq!(told(&OwnError(None)), "OwnError");
    let cause = io::Error::from(io::ErrorKind::BrokenPipe);
    assert_eq!(
        told(&OwnError(Some(cause))),
        "OwnError caused by BrokenPipe"
    );
}

/// An error that is its own cause.
#[derive(Debug)]
struct Endless;

impl fmt::Display for Endless {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(PRIVATE)
    }
}

impl StdError for Endless {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        Some(self)
    }
}

#[test]
fn an_endless_chain_ends() {
    assert_eq!(told(&Endless), "Endless");
}

fn refused(code: &str) -> Error {
    let mut headers = HeaderMap::new();
    headers.insert("x-request-id", HeaderValue::from_static("req_7"));
    let cause = ServiceError::new(StatusCode::TOO_MANY_REQUESTS, headers, "")
        .with_code(Some(code.to_owned()))
        .with_message(Some(PRIVATE.to_owned()));
    Error::new(ErrorKind::ChatClient, format!("no answer: {cause}")).with_source(cause)
}

#[test]
fn a_refusal_of_a_service_has_its_safe_facts() {
    assert_eq!(
        told(&refused("rate_limit_exceeded")),
        "ChatClient (status 429, code rate_limit_exceeded, request req_7)"
    );
    // The service, or somebody between, can write a sentence into the code.
    assert_eq!(
        told(&refused(PRIVATE)),
        "ChatClient (status 429, request req_7)"
    );
}

#[test]
fn a_detail_of_an_error_gives_the_facts_too() {
    let status = Error::new(ErrorKind::Integration, PRIVATE).with_detail(StatusCode::NOT_FOUND);
    assert_eq!(told(&status), "Integration (status 404)");
    let facts = ServiceFacts::default().with_code(Some("23505"));
    let inner = Error::new(ErrorKind::Integration, PRIVATE).with_detail(facts);
    let outer = Error::new(ErrorKind::Storage, PRIVATE).with_source(inner);
    assert_eq!(told(&outer), "Storage caused by Integration (code 23505)");
    let empty = Error::new(ErrorKind::Storage, PRIVATE).with_detail(ServiceFacts::default());
    assert_eq!(told(&empty), "Storage");
}

#[test]
fn a_private_text_is_hidden() {
    assert_eq!(
        telemetry(false).log_private(PRIVATE).to_string(),
        "<hidden>"
    );
    assert_eq!(telemetry(true).log_private(PRIVATE).to_string(), PRIVATE);
}

#[test]
fn the_debug_form_is_no_way_around() {
    let error = Error::new(ErrorKind::Storage, PRIVATE);
    let telemetry = telemetry(false);
    assert_eq!(format!("{:?}", telemetry.log_text(&error)), "Storage");
    assert_eq!(format!("{:?}", telemetry.log_private(PRIVATE)), "<hidden>");
}

#[test]
fn an_own_setting_of_the_program_wins() {
    let error = Error::new(ErrorKind::Storage, PRIVATE);
    let shown = telemetry(false).log_text(&error).shown_when(true);
    assert_eq!(shown.to_string(), format!("Storage: {PRIVATE}"));
    let hidden = telemetry(true).log_text(&error).shown_when(false);
    assert_eq!(hidden.to_string(), "Storage");
    let shown = telemetry(false).log_private(PRIVATE).shown_when(true);
    assert_eq!(shown.to_string(), PRIVATE);
    let hidden = telemetry(true).log_private(PRIVATE).shown_when(false);
    assert_eq!(hidden.to_string(), "<hidden>");
}

/// Nothing in this process turns the switch on.
#[test]
fn the_process_is_private_without_a_setting() {
    let error = Error::new(ErrorKind::Storage, PRIVATE);
    assert_eq!(log_text(&error).to_string(), "Storage");
    assert_eq!(log_private(PRIVATE).to_string(), "<hidden>");
}
