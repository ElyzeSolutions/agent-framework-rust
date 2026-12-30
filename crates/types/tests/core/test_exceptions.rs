use std::error::Error as _;
use std::io;

use agent_framework_types::{Error, ErrorKind};

#[test]
fn test_exception_with_inner_exception() {
    let error =
        Error::new(ErrorKind::Agent, "test message").with_source(io::Error::other("inner error"));
    assert_eq!(error.message(), "test message");
    assert_eq!(error.to_string(), "test message");
    assert_eq!(error.source().unwrap().to_string(), "inner error");
    assert!(error.downcast_ref::<io::Error>().is_some());
}

#[test]
fn test_exception_without_inner_exception() {
    let error = Error::new(ErrorKind::Agent, "test message");
    assert_eq!(error.message(), "test message");
    assert!(error.source().is_none());
}

#[test]
fn test_response_invalidated_exception_is_public_and_picklable() {
    let error = Error::new(
        ErrorKind::ResponseInvalidated,
        "partial response output was invalidated",
    )
    .with_source(io::Error::other("provider stream failed"));
    // A copy that leaves the place of the error, as the pickle of Python does.
    let copy = std::thread::spawn({
        let error = error.clone();
        move || error
    })
    .join()
    .unwrap();

    assert!(error.kind().is_chat_client());
    assert_ne!(error.kind(), ErrorKind::ChatClientInvalidResponse);
    assert_eq!(copy.kind(), ErrorKind::ResponseInvalidated);
    assert_eq!(copy.message(), "partial response output was invalidated");
    assert_eq!(copy.source().unwrap().to_string(), "provider stream failed");
    assert!(copy.downcast_ref::<io::Error>().is_some());
}
