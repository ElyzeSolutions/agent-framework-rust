//! Wrong options for long calls are an error before the first request.

use std::time::Duration;

use agent_framework_core::Values;
use agent_framework_mcp::TaskOptions;

use crate::support::fake::{FakeServer, tool};
use crate::support::names;

/// The build fails and the error names the option.
fn refused(name: &str, options: TaskOptions) {
    let fake = FakeServer::new().with_tools([tool("tool")]);
    let error = fake.builder().tasks(options).build().err().unwrap();
    assert!(error.message().contains(name), "{error}");
    assert_eq!(fake.connects(), 0);
}

#[tokio::test]
async fn list_agent_tools_with_tasks_wraps_all_tools_async() {
    let fake = FakeServer::new().with_tools([tool("first"), tool("second")]);
    let server = fake.builder().tasks(TaskOptions::default()).build();
    let tools = server.unwrap().tools(&Values::new(), None).await.unwrap();
    assert_eq!(names(&tools), ["first", "second"]);
}

#[test]
fn list_agent_tools_with_tasks_non_positive_stuck_poll_limit_throws_async() {
    let options = TaskOptions {
        max_stuck_polls: 0,
        ..TaskOptions::default()
    };
    refused("max_stuck_polls", options);
}

#[test]
fn list_agent_tools_with_tasks_non_positive_input_request_limit_throws_async() {
    let options = TaskOptions {
        max_questions: 0,
        ..TaskOptions::default()
    };
    refused("max_questions", options);
}

fn cancel_timeout(cancel_timeout: Duration) {
    let options = TaskOptions {
        cancel_timeout,
        ..TaskOptions::default()
    };
    refused("cancel_timeout", options);
}

#[test]
fn list_agent_tools_with_tasks_non_positive_cancellation_timeout_throws_async() {
    cancel_timeout(Duration::ZERO);
}

#[test]
fn list_agent_tools_with_tasks_sub_millisecond_cancellation_timeout_throws_async() {
    cancel_timeout(Duration::from_nanos(100));
}

fn range(min_interval: Duration, max_interval: Duration) -> TaskOptions {
    TaskOptions {
        min_interval,
        max_interval,
        ..TaskOptions::default()
    }
}

#[test]
fn list_agent_tools_with_tasks_invalid_polling_interval_range_throws_async() {
    let options = range(Duration::from_millis(20), Duration::from_millis(10));
    refused("min_interval", options);
}

#[test]
fn list_agent_tools_with_tasks_polling_range_without_whole_millisecond_throws_async() {
    let options = range(Duration::from_nanos(100), Duration::from_nanos(999_900));
    refused("max_interval", options);
    let options = range(Duration::from_micros(1100), Duration::from_micros(1900));
    refused("max_interval", options);
}

#[test]
fn list_agent_tools_with_tasks_polling_maximum_above_runtime_limit_throws_async() {
    let longest = Duration::from_millis(u64::from(u32::MAX));
    refused("max_interval", range(Duration::from_millis(10), longest));
}
