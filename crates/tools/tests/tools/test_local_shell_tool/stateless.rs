use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;

use agent_framework_tools::shell::parts::{StatelessOptions, Variables, run_stateless};
use agent_framework_tools::shell::{CommandHook, ShellPolicy};
use tempfile::tempdir;

use super::*;
use crate::host::FakeHost;

#[tokio::test]
async fn test_stateless_echo() {
    let result = run(&tool(stateless()), "echo hello").await;
    assert_eq!(result.stdout, "hello\n");
    assert_eq!(result.exit_code, 0);
    assert!(!result.timed_out);
}

#[tokio::test]
async fn test_stateless_exit_code_propagates() {
    let result = run(&tool(stateless()), "sh -c 'exit 7'").await;
    assert_eq!(result.exit_code, 7);
}

#[tokio::test]
async fn test_policy_denies_before_execution() {
    let pattern = r"\brm\s+(?:-[a-zA-Z]*[rf][a-zA-Z]*\s+)+(?:/|~|\*)";
    let tool = tool(LocalShellOptions {
        policy: ShellPolicy::new().with_denylist([pattern]).unwrap(),
        // Nothing can run, also when the policy fails.
        shell: Some("/nonexistent/sh".into()),
        ..stateless()
    });
    let error = tool.run("rm -rf /", None).await.unwrap_err();
    assert!(matches!(error, ShellError::Rejected(_)), "{error:?}");
}

#[tokio::test]
async fn test_allowlist_narrows_to_approved_commands() {
    let tool = tool(LocalShellOptions {
        policy: ShellPolicy::new().with_allowlist([r"^echo\b"]).unwrap(),
        ..stateless()
    });
    assert_eq!(run(&tool, "echo ok").await.stdout, "ok\n");
    let error = tool.run("ls -la", None).await.unwrap_err();
    assert!(matches!(error, ShellError::Rejected(_)), "{error:?}");
}

#[tokio::test]
async fn test_audit_hook_fires_for_allowed_commands() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let hook = {
        let seen = Arc::clone(&seen);
        CommandHook::new(move |command| {
            seen.lock().unwrap().push(command.to_owned());
            Ok(())
        })
    };
    let tool = tool(LocalShellOptions {
        on_command: Some(hook),
        policy: ShellPolicy::new().with_denylist(["denied"]).unwrap(),
        ..stateless()
    });
    run(&tool, "echo hi").await;
    tool.run("denied", None).await.unwrap_err();
    assert_eq!(*seen.lock().unwrap(), ["echo hi"]);
}

/// The real files, and variables that change.
#[derive(Debug)]
struct Changing(Mutex<Variables>);

impl agent_framework_tools::shell::parts::Host for Changing {
    fn is_windows(&self) -> bool {
        false
    }

    fn variables(&self) -> Variables {
        self.0.lock().unwrap().clone()
    }

    fn is_file(&self, path: &str) -> bool {
        Path::new(path).is_file()
    }

    fn is_program(&self, path: &str) -> bool {
        Path::new(path).is_file()
    }
}

#[tokio::test]
async fn test_environment_changes_after_construction_are_inherited() {
    let host = Arc::new(Changing(Mutex::new(std::env::vars_os().collect())));
    let tool = tool(LocalShellOptions {
        host: Arc::clone(&host) as _,
        ..stateless()
    });
    let variable = ("AF_LATE_VALUE".into(), "late".into());
    host.0.lock().unwrap().extend([variable]);
    let result = run(&tool, "echo \"$AF_LATE_VALUE\"").await;
    assert_eq!(result.stdout, "late\n");
}

#[tokio::test]
async fn test_relative_path_entries_are_not_searched_by_the_shell() {
    let folder = tempdir().unwrap();
    let workdir = folder.path().join("repo");
    std::fs::create_dir(&workdir).unwrap();
    let marker = folder.path().join("planted-ran");
    let planted = workdir.join("af-planted-tool");
    let script = format!("#!/bin/sh\ntouch '{}'\n", text(&marker));
    std::fs::write(&planted, script).unwrap();
    let executable = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(&planted, executable).unwrap();

    let path = format!(":.:{}", std::env::var("PATH").unwrap());
    let inherited = FakeHost::posix(&["/bin/sh"]).with("PATH", &path);
    for options in [persistent(), stateless()] {
        let from_env = LocalShellOptions {
            env: [("PATH".to_owned(), Some(path.clone()))].into(),
            ..options.clone()
        };
        let from_host = LocalShellOptions {
            host: Arc::new(inherited.clone()),
            ..options
        };
        for options in [from_env, from_host] {
            let tool = tool(LocalShellOptions {
                workdir: Some(workdir.clone()),
                ..options
            });
            let result = run(&tool, "af-planted-tool").await;
            assert_ne!(result.exit_code, 0);
            assert!(!marker.exists());
            tool.close().await.unwrap();
        }
    }
}

#[tokio::test]
async fn test_run_stateless_adds_powershell_encoding_preamble() {
    let folder = tempdir().unwrap();
    let shell = folder.path().join("pwsh");
    std::fs::write(&shell, "#!/bin/sh\nprintf '%s' \"$2\"\n").unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
    let shell = [text(&shell), "-Command".to_owned()];
    let options = StatelessOptions::default();
    let result = run_stateless(&shell, "Write-Output hi", &options)
        .await
        .unwrap();
    let start = "$OutputEncoding = [Console]::OutputEncoding";
    assert!(result.stdout.starts_with(start), "{result:?}");
    assert!(result.stdout.ends_with("; Write-Output hi"), "{result:?}");
}

/// A command that reads must not get what a person types into the program, for example the answer to an approval.
#[tokio::test]
async fn test_stateless_does_not_inherit_host_stdin() {
    let (reader, writer) = rustix::pipe::pipe().unwrap();
    let data = b"host stdin data that must not be read by the tool\n";
    rustix::io::write(&writer, data).unwrap();
    let original = rustix::io::dup(rustix::stdio::stdin()).unwrap();
    rustix::stdio::dup2_stdin(&reader).unwrap();
    let result = tool(stateless())
        .run("cat", Some(Duration::from_secs(5)))
        .await;
    rustix::stdio::dup2_stdin(&original).unwrap();
    let result = result.unwrap();
    assert_eq!(
        (result.exit_code, &*result.stdout, result.timed_out),
        (0, "", false)
    );
    drop(writer);
    let mut rest = Vec::new();
    std::fs::File::from(reader).read_to_end(&mut rest).unwrap();
    assert_eq!(rest, data);
}
