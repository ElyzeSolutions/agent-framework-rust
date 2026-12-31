//! The tests that need the real interpreter. `MONTY_PROGRAM` is the path of `monty`, from `cargo install monty-runtime`.

use tempfile::TempDir;

use super::*;
use crate::common::real;

const RUNAWAY: &str = "while True:\n    pass";

fn limited(limits: ResourceLimits, tools: Vec<Tool>) -> MontyOptions {
    MontyOptions {
        limits,
        ..with_tools(tools)
    }
}

/// The details of the only content, which is an error.
fn failure(contents: &[Content]) -> &str {
    assert_eq!(contents.len(), 1, "{contents:?}");
    errors(contents)[0].error_details.as_deref().unwrap()
}

/// Notes each call.
fn record(calls: &Arc<AtomicUsize>) -> Tool {
    let calls = Arc::clone(calls);
    let schema = json!({
        "type": "object",
        "properties": {"label": {"type": "string"}},
    });
    Tool::with_schema("record", "", schema, move |_: JsonMap, _| {
        calls.fetch_add(1, Ordering::SeqCst);
        std::future::ready("recorded")
    })
}

#[tokio::test]
async fn test_duration_limits_stop_execution_with_a_timeout() {
    let time = Some(Duration::from_millis(1));
    let feed = ResourceLimits {
        max_feed_duration: time,
        ..ResourceLimits::default()
    };
    let turn = ResourceLimits {
        max_turn_duration: time,
        ..ResourceLimits::default()
    };
    for limits in [feed, turn] {
        let tool = provider(real(), limited(limits, vec![])).tool();
        let contents = in_time(execute(&tool, RUNAWAY)).await;
        assert_eq!(
            failure(&contents),
            "The code ran longer than 0.001 seconds."
        );
    }
}

/// The usual limit is 30 seconds. Here it is shorter, as in the test of Python.
#[tokio::test]
async fn test_default_feed_duration_limit_stops_runaway_guest_code() {
    let usual = ResourceLimits::default();
    assert_eq!(usual.max_feed_duration, Some(Duration::from_secs(30)));
    let limits = ResourceLimits {
        max_feed_duration: Some(Duration::from_millis(300)),
        ..usual
    };
    let tool = provider(real(), limited(limits, vec![])).tool();
    let contents = in_time(execute(&tool, RUNAWAY)).await;
    assert_eq!(failure(&contents), "The code ran longer than 0.3 seconds.");
}

#[tokio::test]
async fn test_runaway_guest_code_does_not_block_the_event_loop() {
    let folder = TempDir::new().unwrap();
    fs::write(folder.path().join("value.txt"), "value").unwrap();
    let read = "from pathlib import Path\nPath('/input/value.txt').read_text()\n";
    let read_nothing = format!(
        "from pathlib import Path\ntry:\n    Path('/input/value.txt').read_text()\nexcept Exception:\n    pass\n{RUNAWAY}"
    );
    for (code, has_mount) in [
        (RUNAWAY.to_owned(), false),
        (format!("await record()\n{RUNAWAY}"), false),
        (read_nothing, false),
        (format!("{read}{RUNAWAY}"), true),
    ] {
        let limits = ResourceLimits {
            max_feed_duration: Some(Duration::from_secs(1)),
            ..ResourceLimits::default()
        };
        let mut options = limited(limits, vec![record(&Arc::default())]);
        options.workspace_root = has_mount.then(|| folder.path().to_owned());
        let tool = provider(real(), options).tool();
        let mut longest = Duration::ZERO;
        let mut last = Instant::now();
        let heartbeat = async {
            loop {
                sleep(Duration::from_millis(10)).await;
                longest = longest.max(last.elapsed());
                last = Instant::now();
            }
        };
        let contents = tokio::select! {
            contents = in_time(execute(&tool, &code)) => contents,
            () = heartbeat => unreachable!("it never ends"),
        };
        assert_eq!(failure(&contents), "The code ran longer than 1 seconds.");
        assert!(longest < Duration::from_millis(500), "{longest:?}");
    }
}

#[tokio::test]
async fn test_positional_tool_call_is_rejected_before_any_host_tool_runs() {
    let calls = Arc::default();
    let tool = provider(real(), with_tools(vec![record(&calls)])).tool();
    let code = "await record(label=\"first\")\nawait record(\"second\")";
    let contents = in_time(execute(&tool, code)).await;
    let details = failure(&contents).to_lowercase();
    assert!(details.contains("positional"), "{details}");
    // The check comes before the code, so the good first call does not run.
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn test_typed_call_with_undeclared_keyword_is_rejected_before_any_host_tool_runs() {
    let calls = Arc::default();
    let tool = provider(real(), with_tools(vec![record(&calls)])).tool();
    let contents = in_time(execute(&tool, "await record(label=\"x\", extra=1)")).await;
    let details = failure(&contents);
    assert!(details.contains("unknown-argument"), "{details}");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}
