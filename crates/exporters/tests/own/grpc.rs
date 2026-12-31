//! Requests with gRPC.

use std::time::Duration;

use agent_framework_exporters::{Compression, Exporters, Setup};
use agent_framework_testkit::in_another_process;
use tonic::codec::CompressionEncoding;
use tonic::{Code, Status};

use super::service::Service;
use super::{OTHER_SERVICE, start, work};

/// Sends one span. The measurements and the logs have no service here, so their failure does not count.
async fn send(exporters: &Exporters) {
    work(exporters);
    let limit = Duration::from_secs(30);
    let _ = tokio::time::timeout(limit, exporters.flush())
        .await
        .unwrap();
}

#[tokio::test]
async fn only_what_the_program_says_goes_out() {
    if !in_another_process("grpc::only_what_the_program_says_goes_out", &OTHER_SERVICE) {
        return;
    }
    let forms = [
        (Compression::None, None),
        (Compression::Gzip, Some(CompressionEncoding::Gzip)),
        (Compression::Deflate, Some(CompressionEncoding::Deflate)),
    ];
    for (compression, form) in forms {
        let service = Service::default();
        // It refuses a body in another form.
        let port = service.run(form, None).await;
        let setup = Setup::new()
            .service_name("desk")
            .otlp_endpoint(format!("http://127.0.0.1:{port}"))
            .otlp_headers([("x-api-key", "mine")])
            .otlp_compression(compression);
        send(&start(setup)).await;
        let seen = service.seen();
        assert_eq!(seen.len(), 1, "{compression:?}");
        let (headers, body) = &seen[0];
        let used = headers
            .get("grpc-encoding")
            .map(|form| form.to_str().unwrap());
        let wanted = form.map(|form| match form {
            CompressionEncoding::Deflate => "deflate",
            _ => "gzip",
        });
        assert_eq!(used, wanted);
        assert_eq!(headers.get("x-api-key").unwrap(), "mine");
        assert!(headers.get("authorization").is_none());
        assert!(headers.get("x-env").is_none());
        let resource = body.resource_spans[0].resource.as_ref().unwrap();
        let mut attributes = resource.attributes.iter();
        assert!(attributes.any(|one| one.key == "service.name"));
        assert_eq!(body.resource_spans[0].scope_spans[0].spans[0].name, "work");
    }
}

/// How many requests a service gets that fails first with these answers.
async fn tries(failures: Vec<Status>) -> usize {
    let service = Service::failing(failures);
    let port = service.run(None, None).await;
    let setup = Setup::new().otlp_endpoint(format!("http://127.0.0.1:{port}"));
    send(&start(setup)).await;
    service.seen().len()
}

#[tokio::test]
async fn a_failure_that_can_pass_gets_three_more_tries() {
    let busy = || Status::new(Code::Unavailable, "busy");
    assert_eq!(tries(vec![busy()]).await, 2);
    assert_eq!(tries(vec![busy(), busy(), busy(), busy(), busy()]).await, 4);
}

#[tokio::test]
async fn a_failure_that_stays_gets_no_other_try() {
    for code in [
        Code::InvalidArgument,
        Code::Unauthenticated,
        Code::ResourceExhausted,
    ] {
        assert_eq!(tries(vec![Status::new(code, "no")]).await, 1, "{code:?}");
    }
}

#[tokio::test]
async fn a_service_can_say_when_to_come_back() {
    use tonic_types::{ErrorDetails, StatusExt as _};
    let wait = Some(Duration::from_millis(150));
    let details = ErrorDetails::with_retry_info(wait);
    let full = Status::with_error_details(Code::ResourceExhausted, "full", details);
    let start = std::time::Instant::now();
    assert_eq!(tries(vec![full]).await, 2);
    assert!(start.elapsed() >= Duration::from_millis(150));
}

/// The text of a service can repeat a key.
#[tokio::test]
async fn an_error_has_the_code_and_not_the_text_of_the_service() {
    let refused = Status::new(Code::Unauthenticated, "wrong key secret-7");
    let service = Service::failing([refused]);
    let port = service.run(None, None).await;
    let exporters = start(Setup::new().otlp_endpoint(format!("http://127.0.0.1:{port}")));
    work(&exporters);
    let error = format!("{:?}", exporters.flush().await.unwrap_err());
    assert!(!error.contains("secret-7"), "{error}");
}

#[tokio::test]
async fn the_time_limit_holds_for_all_tries() {
    let busy = || Status::new(Code::Unavailable, "busy");
    let service = Service::failing([busy(), busy(), busy(), busy()]);
    let port = service.run(None, None).await;
    let setup = Setup::new()
        .otlp_endpoint(format!("http://127.0.0.1:{port}"))
        .otlp_timeout(Duration::from_millis(50));
    send(&start(setup)).await;
    assert_eq!(service.seen().len(), 1);
}
