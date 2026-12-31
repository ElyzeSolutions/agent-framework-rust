use agent_framework_tools::shell::parts::{
    Input, ThisHost, Variables, add_command_flag, find_executable, is_powershell,
    require_full_path, resolve_shell, restrict_executable_search,
};
use agent_framework_tools::shell::{ShellCommand, ShellError};

use crate::host::{FakeHost, strings};

mod overrides;
mod search;

const TRUSTED: &str = r"C:\Trusted\bin";
const POWERSHELL_7: &str = r"C:\Program Files\PowerShell\7";
const WINDOWS_POWERSHELL: &str = r"C:\Windows\System32\WindowsPowerShell\v1.0";

fn chosen(line: &str, input: Input, host: &FakeHost) -> Result<Vec<String>, ShellError> {
    resolve_shell(Some(&ShellCommand::from(line)), input, host)
}

fn posix(line: &str, input: Input) -> Vec<String> {
    chosen(line, input, &FakeHost::default()).unwrap()
}

fn variables(pairs: &[(&str, &str)]) -> Variables {
    let pairs = pairs.iter();
    pairs
        .map(|(name, value)| (name.into(), value.into()))
        .collect()
}

#[test]
fn test_resolve_shell_windows_defaults_and_missing_binary() {
    let program = format!(r"{POWERSHELL_7}\pwsh.exe");
    let host = FakeHost::windows(POWERSHELL_7, &[&program]);
    let shell = resolve_shell(None, Input::Session, &host).unwrap();
    let options = ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", "-"];
    assert_eq!(shell[0], program);
    assert_eq!(shell[1..], options);

    let host = FakeHost::windows(POWERSHELL_7, &[]);
    let error = resolve_shell(None, Input::Argument, &host).unwrap_err();
    assert!(
        matches!(&error, ShellError::Execution(text) if text.contains("Neither 'pwsh' nor 'powershell'"))
    );
}

#[test]
fn test_resolve_shell_windows_default_ignores_executables_in_the_current_directory() {
    let program = format!(r"{WINDOWS_POWERSHELL}\powershell.exe");
    let planted = [r".\pwsh.exe", r".\pwsh.cmd", r".\powershell.exe", &program];
    let host = FakeHost::windows(&format!(".;{WINDOWS_POWERSHELL}"), &planted);
    assert_eq!(
        resolve_shell(None, Input::Argument, &host).unwrap()[0],
        program
    );

    let planted = [r".\pwsh.exe", r".\powershell.cmd"];
    let host = FakeHost::windows(&format!(".;{TRUSTED}"), &planted);
    let error = resolve_shell(None, Input::Argument, &host).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Neither 'pwsh' nor 'powershell'")
    );
}

#[test]
fn test_resolve_shell_posix_fallbacks() {
    let host = FakeHost::posix(&["/bin/sh"]);
    let shell = resolve_shell(None, Input::Argument, &host).unwrap();
    assert_eq!(shell, ["/bin/sh", "-c"]);

    let host = FakeHost::posix(&["/usr/local/bin/sh"]).with("PATH", "/usr/local/bin");
    let shell = resolve_shell(None, Input::Session, &host).unwrap();
    assert_eq!(shell, ["/usr/local/bin/sh"]);

    let error = resolve_shell(None, Input::Argument, &FakeHost::default()).unwrap_err();
    assert!(error.to_string().contains("No POSIX shell found"));
}

#[test]
fn test_is_powershell_and_command_flag_helpers() {
    assert!(!is_powershell(&[]));
    let mut arguments = Vec::new();
    add_command_flag(&mut arguments);
    assert_eq!(arguments, Vec::<String>::new());
}

#[test]
fn test_stateless_appends_dash_c_for_posix_shell_without_flag() {
    assert_eq!(posix("/bin/bash", Input::Argument), ["/bin/bash", "-c"]);
}

#[test]
fn test_stateless_appends_dash_c_for_pwsh_without_flag() {
    let shell = posix("/usr/bin/pwsh -NoProfile", Input::Argument);
    assert_eq!(shell, ["/usr/bin/pwsh", "-NoProfile", "-Command"]);
}

#[test]
fn test_stateless_preserves_existing_dash_c_flag() {
    assert_eq!(posix("/bin/bash -c", Input::Argument), ["/bin/bash", "-c"]);
}

#[test]
fn test_stateless_preserves_existing_pwsh_command_flag() {
    let shell = posix("/opt/pwsh -NoProfile -Command", Input::Argument);
    assert_eq!(shell, ["/opt/pwsh", "-NoProfile", "-Command"]);
}

#[test]
fn test_interactive_does_not_append_command_flag() {
    assert_eq!(
        posix("/bin/bash --noprofile", Input::Session),
        ["/bin/bash", "--noprofile"]
    );
}
