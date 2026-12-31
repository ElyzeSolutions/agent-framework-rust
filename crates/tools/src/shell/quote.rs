//! Puts a text into a command as one word.

/// The text in single quotation marks for a POSIX shell. Nothing in it has a meaning for the shell.
#[must_use]
pub fn quote_posix(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The text in single quotation marks for PowerShell. Nothing in it has a meaning for the shell.
///
/// PowerShell takes the typographic marks `‘ ’ ‚ ‛` for single quotation marks too.
#[must_use]
pub fn quote_powershell(text: &str) -> String {
    let mut quoted = String::from("'");
    for letter in text.chars() {
        if matches!(letter, '\'' | '\u{2018}'..='\u{201B}') {
            quoted.push(letter);
        }
        quoted.push(letter);
    }
    quoted.push('\'');
    quoted
}
