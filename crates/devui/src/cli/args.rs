//! Reads the words after the name of the program.

use std::path::PathBuf;

use agent_framework_core::Secret;
use tracing::Level;

use crate::Mode;

/// What `devui --help` shows.
pub const HELP: &str = "\
Launch Agent Framework DevUI - Debug interface with OpenAI compatible API

Usage: devui [OPTIONS] [DIRECTORY]

Arguments:
  [DIRECTORY]              Directory with the definitions of agents and workflows (default: current directory)

Options:
  -p, --port <PORT>        Port to run server on (default: 8080)
      --host <HOST>        Host to bind server to (default: 127.0.0.1)
      --no-open            Don't automatically open browser
      --headless           Run without UI (API only)
      --log-level <LEVEL>  DEBUG, INFO, WARNING or ERROR (default: INFO)
      --instrumentation    Write also messages and tool values into the traces
      --mode <MODE>        'developer' (full access, verbose errors) or 'user' (restricted APIs, generic errors)
      --dev, --no-dev      Short forms of --mode developer and --mode user
      --no-auth            Disable Bearer token authentication for loopback-only local development.
                           Non-loopback hosts require auth.
      --auth-token <TOKEN> Custom Bearer token. Required for non-loopback hosts when DEVUI_AUTH_TOKEN is not set.
                           Other people of this computer can see it in the list of programs; the variable is hidden.
      --env <NAME>         Let definitions read this variable of the environment as =Env.NAME. Can be used again.
                           The names in the file .env beside a definition are always allowed. When this file names
                           the address of a service, it must have the key for it too.
      --version            Show the version
  -h, --help               Show this text

Examples:
  devui                    Show the definitions of the current directory
  devui ./agents           Show the definitions of another directory
  devui --port 8000        Use another port
  devui --headless         API only, no UI
";

/// What the developer wants.
#[derive(Debug, Clone)]
#[non_exhaustive]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each one is a word of the command line that is there or not"
)]
pub struct Options {
    /// The folder with the definitions.
    pub directory: PathBuf,
    /// The port.
    pub port: u16,
    /// The address.
    pub host: String,
    /// Open the browser.
    pub opens_browser: bool,
    /// Show the screen, and not only the interface.
    pub has_screen: bool,
    /// The least important line of the log.
    pub level: Level,
    /// Content in the traces.
    pub instrumentation: bool,
    /// Who sits at the screen.
    pub mode: Mode,
    /// Each request needs a token.
    pub has_sign_in: bool,
    /// The token.
    pub token: Option<Secret>,
    /// The variables that a definition may read.
    pub variables: Vec<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            directory: PathBuf::from("."),
            port: 8080,
            host: "127.0.0.1".to_owned(),
            opens_browser: true,
            has_screen: true,
            level: Level::INFO,
            instrumentation: false,
            mode: Mode::Developer,
            has_sign_in: true,
            token: None,
            variables: Vec::new(),
        }
    }
}

/// What the program does.
#[derive(Debug, Clone)]
pub enum Order {
    /// Start the server.
    Serve(Box<Options>),
    /// Show the help.
    Help,
    /// Show the version.
    Version,
}

/// Reads the words. The answer for a mistake is a text for the developer.
///
/// # Errors
///
/// A word is unknown, or its value is missing or wrong.
pub fn parse(words: impl IntoIterator<Item = String>) -> Result<Order, String> {
    let mut words = words.into_iter();
    let mut options = Options::default();
    let mut directory = None;
    let mut only_places = false;
    while let Some(word) = words.next() {
        if only_places || !word.starts_with('-') || word == "-" {
            if directory.replace(PathBuf::from(&word)).is_some() {
                return Err(format!("there is more than one directory: '{word}'"));
            }
            continue;
        }
        let (name, joined) = match word.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_owned())),
            _ => (word.as_str(), None),
        };
        let is_flag = joined.is_none();
        let mut value = || {
            let next = joined.clone().or_else(|| words.next());
            next.ok_or_else(|| format!("the option {name} needs a value"))
        };
        match name {
            "--port" | "-p" => {
                let text = value()?;
                let port = text.parse::<u16>().ok().filter(|port| *port > 0);
                options.port = port.ok_or_else(|| {
                    format!("Invalid port: {text}. Must be integer between 1 and 65535")
                })?;
            }
            "--host" => options.host = value()?,
            "--log-level" => options.level = level(&value()?)?,
            "--mode" => options.mode = mode(&value()?)?,
            "--auth-token" => options.token = Some(Secret::from(value()?)),
            "--env" => options.variables.push(value()?),
            _ if !is_flag => return Err(format!("the option {name} is unknown or has no value")),
            "--" => only_places = true,
            "--no-open" => options.opens_browser = false,
            "--headless" => options.has_screen = false,
            "--instrumentation" => options.instrumentation = true,
            "--dev" => options.mode = Mode::Developer,
            "--no-dev" => options.mode = Mode::User,
            "--no-auth" => options.has_sign_in = false,
            "--version" => return Ok(Order::Version),
            "--help" | "-h" => return Ok(Order::Help),
            _ => return Err(format!("the option {name} is unknown")),
        }
    }
    if let Some(directory) = directory {
        options.directory = directory;
    }
    Ok(Order::Serve(Box::new(options)))
}

fn level(text: &str) -> Result<Level, String> {
    match text.to_ascii_uppercase().as_str() {
        "DEBUG" => Ok(Level::DEBUG),
        "INFO" => Ok(Level::INFO),
        "WARNING" => Ok(Level::WARN),
        "ERROR" => Ok(Level::ERROR),
        _ => Err(format!(
            "'{text}' is no log level. Use DEBUG, INFO, WARNING or ERROR"
        )),
    }
}

fn mode(text: &str) -> Result<Mode, String> {
    match text {
        "developer" => Ok(Mode::Developer),
        "user" => Ok(Mode::User),
        _ => Err(format!("'{text}' is no mode. Use developer or user")),
    }
}
