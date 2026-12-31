use std::time::{Duration, Instant};

use agent_framework_core::types::Content;
use agent_framework_tools::code_act::parts::{CodeResult, contents};
use agent_framework_tools::code_act::{CodeActError, CodeActOptions};

use crate::code::{cause, function, run, unchecked};

fn texts(result: CodeResult) -> Vec<String> {
    let contents = contents(result, Vec::new());
    let texts = contents.iter().filter_map(Content::as_text);
    texts.map(str::to_owned).collect()
}

#[test]
fn build_contents_keeps_channel_order_and_independent_truncation() {
    for (stdout_truncated, stderr_truncated, stdout, stderr) in [
        (
            false,
            true,
            "summary",
            "stderr:\ndiagnostic\n[stderr truncated]",
        ),
        (
            true,
            false,
            "summary\n[stdout truncated]",
            "stderr:\ndiagnostic",
        ),
    ] {
        let result = CodeResult {
            stdout: "summary".to_owned(),
            stderr: "diagnostic".to_owned(),
            stdout_truncated,
            stderr_truncated,
            output: Some(r#"{"count":3}"#.to_owned()),
        };
        assert_eq!(texts(result), [stdout, stderr, "result:\n{\"count\":3}"]);
    }
}

#[test]
fn build_contents_distinguishes_absent_result_from_json_null() {
    let result = |output: Option<&str>| CodeResult {
        output: output.map(str::to_owned),
        ..CodeResult::default()
    };
    let nothing = "Code executed successfully without output.";
    assert_eq!(texts(result(None)), [nothing]);
    assert_eq!(texts(result(Some("null"))), ["result:\nnull"]);
}

/// The program ended, and another one still holds its error output. What came until then is in the error.
#[tokio::test]
async fn read_capped_async_cancellation_retains_only_already_read_output_async() {
    let folder = tempfile::tempdir().unwrap();
    let runner = folder.path().join("runner.py");
    let script = "import subprocess,sys\nsys.stderr.write('partial')\nsys.stderr.flush()\n\
        subprocess.Popen([sys.executable,'-c','import time;time.sleep(30)'],stdin=-3,stdout=-3)\n";
    std::fs::write(&runner, script).unwrap();
    let options = CodeActOptions {
        runner_script: Some(runner),
        ..unchecked()
    };
    let start = Instant::now();
    let error = run(&function(options), "1").await.unwrap_err();
    assert!(start.elapsed() < Duration::from_secs(15));
    assert!(matches!(cause(&error), CodeActError::NoResult(text) if text == "partial"));
}
