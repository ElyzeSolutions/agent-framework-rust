//! The program `devui`: the screen for the definitions of a folder.

mod args;
mod models;

use std::fmt::Display;
use std::io::{self, Write as _};
use std::process::ExitCode;

use agent_framework_core::Environment;
use agent_framework_core::telemetry::SPAN_EVENTS;
use agent_framework_core::types::Result;
use tracing::Level;
use tracing_subscriber::Layer as _;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::fmt;
use tracing_subscriber::layer::SubscriberExt as _;

pub use args::{HELP, Options, Order, parse};

use crate::access::SignIn;
use crate::entity::DefinitionLoader;
use crate::trace::TraceLayer;
use crate::{DevUi, Server};

/// Writes a line for the developer. A closed terminal is no reason to stop.
fn say(text: impl Display) {
    let _ = writeln!(io::stdout(), "{text}");
}

fn complain(text: impl Display) {
    let _ = writeln!(io::stderr(), "Error: {text}");
}

/// The log goes to the terminal. A span can have the words of a person, so the log has only events.
fn start_log(level: Level) {
    let lines = fmt::layer().with_writer(io::stderr);
    let lines = lines.with_filter(filter_fn(move |facts| {
        facts.is_event() && *facts.level() <= level && facts.target() != SPAN_EVENTS
    }));
    let subscriber = tracing_subscriber::registry().with(lines).with(TraceLayer);
    // A program that has its own subscriber keeps it.
    let _ = tracing::subscriber::set_global_default(subscriber);
}

/// Makes the server for the options. The token comes from the environment when the options have none.
///
/// # Errors
///
/// The folder is not there, or the address needs a token.
pub fn server(options: &Options, environment: Environment) -> Result<Server> {
    let variables = options.variables.clone();
    let settings = models::settings(&environment);
    let own = environment.clone();
    let loader = DefinitionLoader::new(move |needs| models::factories(needs, &variables, &own))
        .settings(settings);
    let sign_in = match &options.token {
        _ if !options.has_sign_in => SignIn::Off,
        Some(token) => SignIn::Token(token.clone()),
        None => SignIn::Automatic,
    };
    let devui = DevUi::new()
        .folder(&options.directory, loader)
        .host(&options.host)
        .port(options.port)
        .mode(options.mode)
        .sign_in(sign_in)
        .environment(environment)
        .open_browser(options.opens_browser && options.has_screen)
        .instrumentation(options.instrumentation);
    if options.has_screen {
        devui.build()
    } else {
        devui.without_screen().build()
    }
}

/// The whole program. The words are the ones after its name.
pub async fn run(words: impl IntoIterator<Item = String>) -> ExitCode {
    let options = match parse(words) {
        Ok(Order::Serve(options)) => options,
        Ok(Order::Help) => {
            say(HELP);
            return ExitCode::SUCCESS;
        }
        Ok(Order::Version) => {
            say(format_args!(
                "Agent Framework DevUI {}",
                env!("CARGO_PKG_VERSION")
            ));
            return ExitCode::SUCCESS;
        }
        Err(text) => {
            complain(format_args!("{text}\nSee devui --help."));
            // The usual number for a wrong word on the command line.
            return ExitCode::from(2);
        }
    };
    let directory = options.directory.display();
    if !options.directory.exists() {
        complain(format_args!("Directory '{directory}' does not exist"));
        return ExitCode::FAILURE;
    }
    if !options.directory.is_dir() {
        complain(format_args!("'{directory}' is not a directory"));
        return ExitCode::FAILURE;
    }
    start_log(options.level);
    let server = match server(&options, Environment::process()) {
        Ok(server) => server,
        Err(error) => {
            complain(error);
            return ExitCode::FAILURE;
        }
    };
    say(format_args!(
        "Agent Framework DevUI\nEntities directory: {directory}\nServer URL: {}\nUI enabled: {}\nEntities: {}",
        server.address(),
        if options.has_screen { "Yes" } else { "No" },
        server.runner().registry.list().len(),
    ));
    match server.serve_until_ctrl_c().await {
        Ok(()) => {
            say("Agent Framework DevUI ended");
            ExitCode::SUCCESS
        }
        Err(error) => {
            complain(error);
            ExitCode::FAILURE
        }
    }
}
