//! Nobody ran these tests yet: the build machines have no Windows.

use std::process::Stdio;
use std::time::Duration;

use agent_framework_tools::process::Process;
use tokio::process::Command;

#[tokio::test]
async fn test_kill_via_stdlib_windows_uses_taskkill_and_proc_kill() {
    let mut command = Command::new(r"C:\Windows\System32\cmd.exe");
    command.args(["/d", "/c", "ping -n 30 127.0.0.1"]);
    command.stdin(Stdio::null()).stdout(Stdio::null());
    let (process, _) = Process::start(command).unwrap();
    assert_eq!(process.exit_code(), None);
    process.kill(Duration::from_secs(5)).await;
    assert!(process.exit_code().is_some());
}
