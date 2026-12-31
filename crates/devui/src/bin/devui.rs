//! Shows the agents and workflows of a folder on your own computer. `devui --help` shows the options.

use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    // A name with letters that are no text is then a name that is not there.
    let words = std::env::args_os()
        .skip(1)
        .map(|word| word.to_string_lossy().into_owned());
    agent_framework_devui::cli::run(words).await
}
