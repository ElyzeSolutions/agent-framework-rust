//! .NET: `ExternalResponsePortCorrelationTests.cs`.

use super::helpers::{asking, done, failed};

#[tokio::test]
async fn add_external_response_async_rejects_unknown_request_id_async() {
    let workflow = asking();
    done(workflow.run("data".to_owned())).await;
    let stray = workflow.resume().answer("no-such-request", "x".to_owned());
    let error = failed(stray).await;
    assert!(error.message().contains("no-such-request"), "{error}");
    let open = workflow.open_requests();
    assert_eq!((open.len(), &*open[0].request_id), (1, "asked"));
    done(workflow.resume().answer("asked", "x".to_owned())).await;
    assert_eq!(workflow.open_requests().len(), 0);
}
