//! Opens the screen in the browser of the developer.

use agent_framework_program::{ChildLauncher, Launcher as _, ProgramCommand, variables};

fn command(address: &str) -> ProgramCommand {
    let (program, first): (_, &[&str]) = if cfg!(target_os = "macos") {
        ("/usr/bin/open", &[])
    } else if cfg!(windows) {
        ("rundll32", &["url.dll,FileProtocolHandler"])
    } else {
        ("xdg-open", &[])
    };
    let mut command = ProgramCommand::new(program);
    let arguments = first.iter().chain([&address]);
    command.arguments = arguments.map(|text| (*text).to_owned()).collect();
    // A program for the desktop finds the screen of the person with these.
    command.environment = variables(|name| {
        let starts = [
            "XDG_",
            "DBUS_",
            "WAYLAND_",
            "BROWSER",
            "DISPLAY",
            "XAUTHORITY",
        ];
        starts.iter().any(|start| name.starts_with(start))
    });
    command
}

/// Starts the browser in the background. The server works without it.
pub(crate) fn open(address: &str) {
    let command = command(address);
    tokio::spawn(async move {
        if let Ok(mut program) = ChildLauncher.launch(command).await {
            // Some systems keep the program as long as the browser is open.
            program.running.wait().await;
        } else {
            tracing::warn!("the browser did not open");
        }
    });
}
