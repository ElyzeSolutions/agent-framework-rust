use agent_framework_tools::shell::OutputLimits;

use super::*;

/// How much is kept while the command runs is tested at the buffers themselves.
#[tokio::test]
async fn test_output_is_bounded_during_finite_command() {
    let write = |letter: &str| format!("head -c 65536 /dev/zero | tr '\\0' {letter}");
    let stdout = write("x");
    let stderr = format!("{{ {}; }} >&2", write("z"));
    let both = format!("{stdout}; {stderr}");
    let commands = [
        (&stdout, true, false),
        (&stderr, false, true),
        (&both, true, true),
    ];
    let limits = [(32768, 49152), (49152, 32768), (32768, 1024)];
    for (out_limit, err_limit) in limits {
        for options in [persistent(), stateless()] {
            let tool = tool(LocalShellOptions {
                limits: OutputLimits {
                    stdout: out_limit,
                    stderr: err_limit,
                },
                ..options
            });
            tool.start().await.unwrap();
            let session = tool.session();
            let id = match &session {
                Some(session) => session.process_id().await,
                None => None,
            };
            for (command, writes_out, writes_err) in commands {
                let result = run(&tool, command).await;
                assert!(result.truncated && !result.timed_out);
                assert_eq!(result.exit_code, 0);
                let count = |text: &str, letter| text.matches(letter).count();
                let expected = if writes_out { out_limit } else { 0 };
                assert_eq!(count(&result.stdout, 'x'), expected);
                assert_eq!(result.stdout.is_empty(), !writes_out);
                let expected = if writes_err { err_limit } else { 0 };
                assert_eq!(count(&result.stderr, 'z'), expected);
                assert_eq!(result.stderr.is_empty(), !writes_err);
                let healthy = run(&tool, "printf healthy").await;
                assert_eq!((&*healthy.stdout, &*healthy.stderr), ("healthy", ""));
                assert_eq!(healthy.exit_code, 0);
            }
            if let Some(session) = session {
                assert_eq!(session.process_id().await, id);
            }
            tool.close().await.unwrap();
        }
    }
}
