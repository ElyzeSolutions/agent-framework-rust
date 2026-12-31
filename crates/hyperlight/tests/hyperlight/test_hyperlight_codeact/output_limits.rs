//! The limits for files, through the tool.

use agent_framework_core::types::Content;
use agent_framework_hyperlight::{
    HyperlightCodeActProvider, HyperlightError, HyperlightLimits, HyperlightOptions, SandboxLimits,
    execute_code,
};

use crate::common::{details, eventually, execute, provider, texts};
use crate::helpers::{files, idle, usual, with_folder};

/// Runs code with these limits and an empty workspace.
async fn run(code: &str, limits: SandboxLimits) -> Vec<Content> {
    let folder = tempfile::tempdir().unwrap();
    let options = with_folder(folder.path(), limits);
    let provider = provider(&usual().sandboxes(), options);
    execute(&provider.tool(), code).await
}

/// The printed text is there, and one error instead of the files.
fn assert_refused(contents: &[Content], part: &str) {
    assert_eq!(texts(contents), ["guest-finished\n"]);
    assert_eq!(files(contents).len(), 0);
    let details = details(contents).unwrap();
    assert!(details.contains(part), "{details}");
}

#[tokio::test]
async fn test_execute_code_tool_rejects_sparse_output_without_unbounded_read() {
    let contents = run("create-sparse-output", SandboxLimits::default()).await;
    assert_refused(&contents, "per-file output limit");
}

#[tokio::test]
async fn test_execute_code_tool_checks_output_count_before_reading() {
    // The files together are also over the other limits, but nobody comes that far.
    let limits = SandboxLimits {
        max_output_files: 2,
        max_output_total_bytes: 1,
        ..SandboxLimits::default()
    };
    let contents = run("create-count-output", limits).await;
    assert_refused(&contents, "output file count limit of 2");
}

#[tokio::test]
async fn test_execute_code_tool_rejects_cumulative_output_overflow() {
    let limits = SandboxLimits {
        max_output_file_bytes: 3,
        max_output_total_bytes: 5,
        ..SandboxLimits::default()
    };
    let contents = run("create-cumulative-output", limits).await;
    assert_refused(&contents, "5-byte cumulative output limit");
}

#[tokio::test]
async fn test_execute_code_tool_accepts_output_at_exact_limits() {
    let limits = SandboxLimits {
        max_output_files: 2,
        max_output_file_bytes: 3,
        max_output_total_bytes: 5,
        ..SandboxLimits::default()
    };
    let contents = run("create-exact-output", limits).await;
    let expected = [
        ("/output/first.bin", b"abc".to_vec()),
        ("/output/second.bin", b"de".to_vec()),
    ];
    assert_eq!(files(&contents), expected);
    assert_eq!(texts(&contents), ["guest-finished\n"]);
}

#[tokio::test]
async fn test_execute_code_tool_reads_only_observed_file_size_with_large_limits() {
    let limits = SandboxLimits {
        max_output_files: usize::MAX,
        max_output_file_bytes: u64::MAX,
        max_output_total_bytes: u64::MAX,
        ..SandboxLimits::default()
    };
    let contents = run("create-memory-output", limits).await;
    assert_eq!(files(&contents), [("/output/memory.bin", b"data".to_vec())]);
}

#[tokio::test]
async fn test_execute_code_tool_invalidates_entry_when_cleanup_exceeds_bounds() {
    for (code, part) in [
        ("create-wide-output", "traversal entry limit of 100"),
        ("create-deep-output", "nesting depth limit of 32"),
    ] {
        let folder = tempfile::tempdir().unwrap();
        let limits = SandboxLimits {
            max_output_files: 1,
            ..SandboxLimits::default()
        };
        let fake = usual();
        let sandboxes = fake.sandboxes();
        let tool = provider(&sandboxes, with_folder(folder.path(), limits)).tool();
        assert_refused(&execute(&tool, code).await, part);
        let output = fake.setups()[0].output.clone().unwrap();
        eventually(|| !output.exists()).await;

        let contents = execute(&tool, "create-memory-output").await;
        assert_eq!(files(&contents), [("/output/memory.bin", b"data".to_vec())]);
        let setups = fake.setups();
        assert_eq!(setups.len(), 2);
        // Nothing is left for the next run.
        execute(&tool, "ok").await;
        let output = setups[1].output.clone().unwrap();
        assert_eq!(output.read_dir().unwrap().count(), 0);
        assert_eq!(fake.setups().len(), 2);
    }
}

#[test]
fn test_hyperlight_output_limit_options_require_positive_integers() {
    for (name, sandbox) in [
        (
            "max_output_files",
            SandboxLimits {
                max_output_files: 0,
                ..SandboxLimits::default()
            },
        ),
        (
            "max_output_file_bytes",
            SandboxLimits {
                max_output_file_bytes: 0,
                ..SandboxLimits::default()
            },
        ),
        (
            "max_output_total_bytes",
            SandboxLimits {
                max_output_total_bytes: 0,
                ..SandboxLimits::default()
            },
        ),
    ] {
        let options = || HyperlightOptions {
            limits: HyperlightLimits {
                sandbox: sandbox.clone(),
                ..HyperlightLimits::default()
            },
            ..HyperlightOptions::default()
        };
        let sandboxes = usual().sandboxes();
        for error in [
            HyperlightCodeActProvider::new(sandboxes.clone(), options()).unwrap_err(),
            execute_code(sandboxes, options()).unwrap_err(),
        ] {
            assert!(matches!(error, HyperlightError::Options(_)));
            assert!(error.to_string().contains(name));
        }
    }
}

#[test]
fn test_execute_code_tool_uses_finite_default_output_limits() {
    let state = idle(HyperlightOptions::default()).state();
    assert_eq!(state["max_output_files"], 20);
    assert_eq!(state["max_output_file_bytes"], 5 * 1024 * 1024);
    assert_eq!(state["max_output_total_bytes"], 20 * 1024 * 1024);
}

#[tokio::test]
async fn test_default_output_limits_are_forwarded_to_hyperlight_sandbox() {
    let fake = usual();
    let sandboxes = fake.sandboxes();
    let provider = provider(&sandboxes, HyperlightOptions::default());
    execute(&provider.tool(), "None").await;
    let limits = &fake.setups()[0].limits;
    assert_eq!(limits.max_output_file_bytes, 5_242_880);
    assert_eq!(limits.max_output_total_bytes, 20_971_520);
    assert_eq!(limits.max_output_files, 20);
}

#[tokio::test]
async fn test_custom_output_limits_are_forwarded_to_hyperlight_sandbox() {
    let limits = SandboxLimits {
        max_output_files: 3,
        max_output_file_bytes: 7,
        max_output_total_bytes: 11,
        heap_bytes: Some(1 << 20),
        ..SandboxLimits::default()
    };
    let folder = tempfile::tempdir().unwrap();
    let fake = usual();
    let options = with_folder(folder.path(), limits.clone());
    execute(&provider(&fake.sandboxes(), options).tool(), "None").await;
    assert_eq!(fake.setups()[0].limits, limits);
}

#[tokio::test]
async fn test_provider_forwards_output_limits_to_run_tool_and_serializable_state() {
    let limits = SandboxLimits {
        max_output_files: 7,
        max_output_file_bytes: 11,
        max_output_total_bytes: 13,
        ..SandboxLimits::default()
    };
    let folder = tempfile::tempdir().unwrap();
    let fake = usual();
    let sandboxes = fake.sandboxes();
    let provider = provider(&sandboxes, with_folder(folder.path(), limits.clone()));
    let turn = crate::common::turn_of(&provider).await;
    let state: serde_json::Value = turn.session.get("hyperlight_codeact").unwrap().unwrap();
    assert_eq!(state["max_output_files"], 7);
    assert_eq!(state["max_output_file_bytes"], 11);
    assert_eq!(state["max_output_total_bytes"], 13);
    execute(&turn.tools[0], "None").await;
    assert_eq!(fake.setups()[0].limits, limits);
}

#[tokio::test]
async fn test_output_limits_are_isolated_when_registry_is_shared() {
    let folder = tempfile::tempdir().unwrap();
    let fake = usual();
    let sandboxes = fake.sandboxes();
    let tool = |max_output_file_bytes| {
        let limits = SandboxLimits {
            max_output_file_bytes,
            max_output_total_bytes: 10,
            ..SandboxLimits::default()
        };
        provider(&sandboxes, with_folder(folder.path(), limits)).tool()
    };
    let accepted = execute(&tool(4), "create-memory-output").await;
    let refused = execute(&tool(3), "create-memory-output").await;
    assert_eq!(files(&accepted), [("/output/memory.bin", b"data".to_vec())]);
    assert_refused(&refused, "3-byte per-file output limit");
    let setups = fake.setups();
    let limits = setups
        .iter()
        .map(|setup| setup.limits.max_output_file_bytes);
    assert_eq!(limits.collect::<Vec<_>>(), [4, 3]);
}
