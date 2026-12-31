//! What the provider says about its use.

use agent_framework_core::Session;
use agent_framework_core::telemetry::FreshProcess;
use agent_framework_testkit::FakeTransport;

use crate::support::{before, message, provider};

/// `test_lazy_initialization_on_before_run` of Python proves this too.
#[tokio::test]
async fn a_run_marks_the_feature() {
    let process = FreshProcess::start();
    let provider = provider(&FakeTransport::new());
    assert_eq!(process.token(), None);
    before(&provider, &Session::new(), message("Hello", [])).await;
    assert_eq!(process.token(), Some(format!("v1.{:x}", 1_u128 << 67)));
}
