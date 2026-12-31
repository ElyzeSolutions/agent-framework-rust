use agent_framework_tools::shell::ShellCommand;
use agent_framework_tools::shell::parts::{Input, resolve_shell};

use crate::host::{FakeHost, strings};

const SMALL: [&str; 6] = [
    "/bin/sh",
    "/bin/dash",
    "/bin/ash",
    "/usr/bin/busybox",
    "/usr/bin/zsh",
    "/bin/ksh",
];

fn resolve(shell: &str, input: Input, host: &FakeHost) -> Result<Vec<String>, String> {
    let shell = ShellCommand::Arguments(strings(&[shell]));
    resolve_shell(Some(&shell), input, host).map_err(|error| error.to_string())
}

#[test]
fn cmd_argv_uses_command_switches_and_rejects_persistent_mode() {
    let cmd = r"C:\Windows\System32\cmd.exe";
    let host = FakeHost::windows("", &[]);
    let shell = resolve(cmd, Input::Argument, &host).unwrap();
    assert_eq!(shell, [cmd, "/d", "/c"]);
    let error = resolve(cmd, Input::Session, &host).unwrap_err();
    assert!(error.contains("cmd.exe"), "{error}");
}

#[test]
fn sh_variants_stateless_argv_omit_bash_only_flags() {
    for program in SMALL {
        let shell = resolve(program, Input::Argument, &FakeHost::default()).unwrap();
        assert_eq!(shell, [program, "-c"]);
    }
}

#[test]
fn sh_variants_persistent_argv_omit_bash_only_flags() {
    for program in SMALL {
        let shell = resolve(program, Input::Session, &FakeHost::default()).unwrap();
        assert_eq!(shell, [program]);
    }
}
