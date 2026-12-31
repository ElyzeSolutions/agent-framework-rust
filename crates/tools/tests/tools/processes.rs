//! Looks at real processes. The scripts of these tests end by themselves too, so a crash of a test leaves nothing for long.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

/// Whether a process runs. One that ended and only waits for its parent does not count.
pub fn is_alive(id: u32) -> bool {
    let output = Command::new("ps")
        .args(["-o", "stat=", "-p", &id.to_string()])
        .output()
        .unwrap();
    let state = String::from_utf8(output.stdout).unwrap();
    !state.trim().is_empty() && !state.trim().starts_with('Z')
}

/// Waits until the condition holds. After ten seconds the test fails.
pub async fn until(what: &str, mut condition: impl FnMut() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(10), "no {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// The number that a command wrote into a file, as soon as its line is complete.
pub async fn id_in(file: &Path) -> u32 {
    let read = || std::fs::read_to_string(file).unwrap_or_default();
    until("process id in the file", || read().ends_with('\n')).await;
    read().trim().parse().unwrap()
}
