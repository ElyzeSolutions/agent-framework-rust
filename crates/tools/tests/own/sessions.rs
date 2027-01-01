//! Sessions that end in the middle of their work, and strange input.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_framework_core::types::JsonMap;
use agent_framework_core::{ContextProvider as _, StopToken, ToolContext};
use agent_framework_testkit::Logs;
use agent_framework_tools::shell::{
    LocalShellOptions, LocalShellTool, ShellApproval, ShellEnvironmentOptions,
    ShellEnvironmentProvider, ShellExecutor, ShellFunction, ShellMode,
};
use serde_json::Value;
use tempfile::tempdir;

use crate::processes::{id_in, is_alive, until};

/// A job in the background and a child in front.
const WORK: &str = "sleep 30 & echo $! > job; sh -c 'echo $$ > child; sleep 30; true'";

fn options(folder: &Path) -> LocalShellOptions {
    LocalShellOptions {
        workdir: Some(folder.to_owned()),
        approval: ShellApproval::NotRequired,
        acknowledge_unsafe: true,
        ..LocalShellOptions::default()
    }
}

fn tool(options: LocalShellOptions) -> Arc<LocalShellTool> {
    Arc::new(LocalShellTool::new(options).unwrap())
}

async fn ids(folder: &Path) -> [u32; 2] {
    [
        id_in(&folder.join("job")).await,
        id_in(&folder.join("child")).await,
    ]
}

async fn all_end(ids: &[u32]) {
    until("end of the tree", || ids.iter().all(|id| !is_alive(*id))).await;
}

#[tokio::test]
async fn a_dropped_run_ends_the_shell_and_the_next_one_has_a_new_shell() {
    let folder = tempdir().unwrap();
    let tool = tool(options(folder.path()));
    tool.start().await.unwrap();
    let shell = tool.session().unwrap().process_id().await.unwrap();
    let ids = tokio::select! {
        result = tool.run(WORK, None) => panic!("{result:?}"),
        ids = ids(folder.path()) => ids,
    };
    all_end(&[shell, ids[0], ids[1]]).await;
    let result = tool.run("printf alive", None).await.unwrap();
    assert_eq!(result.stdout, "alive");
}

#[tokio::test]
async fn a_dropped_tool_ends_jobs_in_the_background() {
    let folder = tempdir().unwrap();
    let tool = tool(options(folder.path()));
    let result = tool
        .run("sleep 30 > /dev/null 2>&1 & echo $! > job", None)
        .await;
    assert_eq!(result.unwrap().exit_code, 0);
    let job = id_in(&folder.path().join("job")).await;
    assert!(is_alive(job));
    drop(tool);
    all_end(&[job]).await;
}

#[tokio::test]
async fn a_closed_tool_ends_jobs_in_the_background() {
    let folder = tempdir().unwrap();
    let tool = tool(options(folder.path()));
    let job = "(trap '' TERM; echo $(exec sh -c 'echo $PPID') > job; i=0; while [ $i -lt 200 ]; do i=$((i + 1)); sleep 0.1; done) &";
    tool.run(job, None).await.unwrap();
    let job = id_in(&folder.path().join("job")).await;
    tool.close().await.unwrap();
    all_end(&[job]).await;
}

#[tokio::test]
async fn a_dropped_close_still_ends_everything() {
    let folder = tempdir().unwrap();
    let tool = tool(options(folder.path()));
    // The shell does not listen, so the close needs more time than it gets.
    tool.run("trap '' TERM; sleep 30 & echo $! > job", None)
        .await
        .unwrap();
    let job = id_in(&folder.path().join("job")).await;
    let closed = tokio::time::timeout(Duration::from_micros(1), tool.close()).await;
    drop(closed);
    all_end(&[job]).await;
}

/// The job in the background still holds the outputs of the shell.
#[tokio::test]
async fn a_shell_that_dies_during_a_command_is_noticed_at_once() {
    let folder = tempdir().unwrap();
    let tool = tool(LocalShellOptions {
        timeout: None,
        ..options(folder.path())
    });
    let run = tool.run("sleep 30 & echo $! > job; kill -KILL $$", None);
    let result = tokio::time::timeout(Duration::from_secs(10), run).await;
    let error = result.unwrap().unwrap_err().to_string();
    assert!(error.contains("before emitting sentinel"), "{error}");
    let job = id_in(&folder.path().join("job")).await;
    all_end(&[job]).await;
    let result = tool.run("printf alive", None).await.unwrap();
    assert_eq!(result.stdout, "alive");
}

#[tokio::test]
async fn a_dropped_start_ends_a_slow_shell() {
    let folder = tempdir().unwrap();
    let slow = "echo $$ > slow; i=0; while [ $i -lt 200 ]; do i=$((i + 1)); sleep 0.1; done";
    let slow = ["/bin/sh", "-c", slow].map(str::to_owned).to_vec();
    let tool = tool(LocalShellOptions {
        shell: Some(slow.into()),
        ..options(folder.path())
    });
    let file = folder.path().join("slow");
    let id = tokio::select! {
        result = tool.start() => panic!("{result:?}"),
        id = id_in(&file) => id,
    };
    all_end(&[id]).await;
}

#[tokio::test]
async fn a_program_that_is_no_shell_is_explained() {
    let folder = tempdir().unwrap();
    let program = ["/bin/sh", "-c", "echo 'not a shell' >&2; exit 5"];
    let tool = tool(LocalShellOptions {
        shell: Some(program.map(str::to_owned).to_vec().into()),
        ..options(folder.path())
    });
    let error = tool.start().await.unwrap_err().to_string();
    assert!(
        error.starts_with("could not detect the persistent shell type"),
        "{error}"
    );
    assert!(error.ends_with("; shell stderr: not a shell"), "{error}");
}

#[tokio::test]
async fn a_stopped_agent_run_ends_the_command() {
    for mode in [ShellMode::Persistent, ShellMode::Stateless] {
        let folder = tempdir().unwrap();
        let tool = tool(LocalShellOptions {
            mode,
            ..options(folder.path())
        });
        let function = tool.as_function(ShellFunction::default());
        let token = StopToken::new();
        let context = ToolContext {
            stop: token.clone(),
            ..ToolContext::default()
        };
        let arguments = JsonMap::from_iter([("command".to_owned(), Value::from(WORK))]);
        let stop = async {
            let ids = ids(folder.path()).await;
            token.stop("enough");
            ids
        };
        let (result, ids) = tokio::join!(function.invoke(arguments, context), stop);
        assert!(result.is_err());
        all_end(&ids).await;
    }
}

#[tokio::test]
async fn a_very_long_command_reaches_the_shell() {
    let folder = tempdir().unwrap();
    let tool = tool(options(folder.path()));
    // Much more than a pipe can hold.
    let text = "it's ".repeat(200_000);
    let command = format!("cat <<'EOF' | wc -c\n{text}\nEOF");
    let result = tool.run(&command, None).await.unwrap();
    assert_eq!(result.stdout.trim(), (text.len() + 1).to_string());
}

#[tokio::test]
async fn a_command_cannot_write_the_end_of_another_one() {
    let folder = tempdir().unwrap();
    let tool = tool(options(folder.path()));
    let fake = "printf '\\n__AF_END_00000000000000000000000000000000___0\\n'; printf after; false";
    let result = tool.run(fake, None).await.unwrap();
    assert_eq!(result.exit_code, 1);
    assert!(result.stdout.ends_with("after"));
}

#[tokio::test]
async fn a_relative_working_directory_means_the_same_after_a_cd() {
    let tool = tool(options(Path::new("tests")));
    let first = tool.run("cd / && pwd", None).await.unwrap();
    assert_eq!(first.stdout, "/");
    let second = tool.run("pwd", None).await.unwrap();
    assert!(second.stdout.ends_with("/tests"), "{second:?}");
}

#[tokio::test]
async fn values_of_variables_are_not_in_the_debug_text() {
    let folder = tempdir().unwrap();
    let tool = tool(LocalShellOptions {
        env: [("AF_TOKEN".to_owned(), Some("secret-value".to_owned()))].into(),
        ..options(folder.path())
    });
    let result = tool.run("printf \"$AF_TOKEN\"", None).await.unwrap();
    assert_eq!(result.stdout, "secret-value");
    let text = format!("{tool:?}");
    assert!(
        text.contains("AF_TOKEN") && !text.contains("secret-value"),
        "{text}"
    );
}

/// The shell ended and left a job. The next command first ends it, and somebody drops this command in the middle.
#[tokio::test]
async fn a_run_dropped_while_the_old_shell_ends_leaves_nothing() {
    let folder = tempdir().unwrap();
    let tool = tool(options(folder.path()));
    let job = "(trap '' TERM; echo $(exec sh -c 'echo $PPID') > job; i=0; while [ $i -lt 200 ]; do i=$((i + 1)); sleep 0.1; done) \
               > /dev/null 2>&1 & (sleep 0.2; kill -9 $$) > /dev/null 2>&1 & true";
    assert_eq!(tool.run(job, None).await.unwrap().exit_code, 0);
    let job = id_in(&folder.path().join("job")).await;
    let start = Instant::now();
    while tool.session().unwrap().process_id().await.is_some() {
        assert!(start.elapsed() < Duration::from_secs(10));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(is_alive(job));
    let started = tool.run("touch started", None);
    // The job does not listen, so its end takes two seconds.
    let started = tokio::time::timeout(Duration::from_millis(500), started).await;
    assert!(started.is_err());
    all_end(&[job]).await;
    assert!(!folder.path().join("started").exists());
    let result = tool.run("printf alive", None).await.unwrap();
    assert_eq!(result.stdout, "alive");
}

/// The model chooses the folder with `cd`, and its name can say something about a person.
#[tokio::test]
async fn the_log_has_no_folder_that_the_model_chose() {
    let logs = Logs::start();
    let folder = tempdir().unwrap();
    let tool = LocalShellTool::new(LocalShellOptions {
        workdir: Some(folder.path().to_owned()),
        keep_directory: true,
        approval: ShellApproval::NotRequired,
        acknowledge_unsafe: true,
        ..LocalShellOptions::default()
    });
    let tool = tool.unwrap();
    let command = "mkdir 'balance of ana 1200' && cd 'balance of ana 1200'";
    tool.run(command, None).await.unwrap();
    tool.run("echo hi", None).await.unwrap();
    let lines = logs.texts().concat();
    let real = folder.path().canonicalize().unwrap();
    assert_eq!(lines.matches(real.to_str().unwrap()).count(), 1, "{lines}");
    assert!(lines.contains("<hidden>"), "{lines}");
    assert!(!lines.contains("balance of ana"), "{lines}");
}

/// The next command finds the folder and the variables of the last one. So a server must not give one such shell to two people.
#[test]
fn a_shell_that_goes_on_is_a_memory_of_its_agent() {
    let [first, second] = [(); 2].map(|()| tool(LocalShellOptions::default()));
    let ids = |tool: &Arc<LocalShellTool>| tool.as_function(ShellFunction::default()).state_ids();
    assert_eq!(first.state_ids().len(), 1);
    assert_eq!(ids(&first), first.state_ids());
    assert_ne!(ids(&second), first.state_ids());
    let shell: Arc<dyn ShellExecutor> = Arc::<LocalShellTool>::clone(&first);
    let provider = ShellEnvironmentProvider::new(shell, ShellEnvironmentOptions::default());
    assert_eq!(provider.state_ids(), first.state_ids());

    let each_time = tool(LocalShellOptions {
        mode: ShellMode::Stateless,
        ..LocalShellOptions::default()
    });
    assert_eq!(ids(&each_time), []);
}

#[tokio::test]
async fn the_model_knows_where_the_next_command_starts() {
    let folder = tempdir().unwrap();
    for (workdir, keep_directory, stays) in [
        (Some(folder.path()), false, false),
        (Some(folder.path()), true, true),
        (None, false, true),
    ] {
        let tool = tool(LocalShellOptions {
            workdir: workdir.map(Into::into),
            keep_directory,
            ..options(folder.path())
        });
        let description = tool.as_function(ShellFunction::default());
        let description = &description.spec().description;
        assert_eq!(
            description.contains("`cd` does not persist"),
            !stays,
            "{description}"
        );
        assert!(description.contains("persistent session"));
        assert!(description.contains("environment variables from previous calls are preserved"));
    }
}
