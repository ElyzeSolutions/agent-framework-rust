//! Python replaces the calls of the system. These tests look at real processes instead.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

use agent_framework_tools::process::taskkill;

const WINDOWS: &str = r"C:\Windows\System32\taskkill.exe";

#[test]
fn test_resolve_taskkill_uses_systemroot_and_caches() {
    let is_file = |path: &str| path.ends_with("taskkill.exe");
    let path = taskkill::path(Some(r"C:\Windows"), is_file);
    assert_eq!(path.as_deref(), Some(WINDOWS));
    let path = taskkill::path(Some(r"D:\Windows\"), is_file);
    assert_eq!(path.as_deref(), Some(r"D:\Windows\System32\taskkill.exe"));
    // Without the variable the usual folder counts, and never the working directory.
    for missing in [None, Some("")] {
        let path = taskkill::path(missing, is_file);
        assert_eq!(path.as_deref(), Some(WINDOWS));
    }
}

#[test]
fn test_resolve_taskkill_refuses_the_bare_name_when_the_system_binary_is_missing() {
    assert_eq!(taskkill::path(Some(r"C:\Windows"), |_| false), None);
}
