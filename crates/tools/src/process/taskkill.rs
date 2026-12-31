//! Finds the program of Windows that ends a tree of processes.

/// The full path of `taskkill.exe`, or `None` when it is not in the folder of the system.
///
/// The short name is never used: Windows would look for it in the working directory first, and a file there could take its place.
pub fn path(system_root: Option<&str>, is_file: impl Fn(&str) -> bool) -> Option<String> {
    let root = system_root.filter(|root| !root.is_empty());
    let root = root.unwrap_or(r"C:\Windows").trim_end_matches('\\');
    let path = format!(r"{root}\System32\taskkill.exe");
    is_file(&path).then_some(path)
}
