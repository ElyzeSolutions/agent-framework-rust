//! The image of a deployment: the program `devui` with the folder of the entity.

use std::fs;
use std::io::ErrorKind as IoKind;
use std::path::{Path, PathBuf};

use agent_framework_core::types::{Error, ErrorKind, Result};

use super::config::known_names;
use crate::server::Mode;

/// The first line of a file that this module wrote. Only such a file is written again.
const MARK: &str = "# Written by DevUI. Remove this line to keep your own changes.";

/// The text of the file.
///
/// The token is no part of it. The app in the cloud gets it as a variable of its environment.
fn text(mode: Mode, variables: &[String]) -> String {
    let variables = known_names(variables).into_iter();
    let allowed = variables.fold(String::new(), |all, name| {
        all + r#", "--env", ""# + &name + "\""
    });
    format!(
        r#"{MARK}
FROM rust:1-trixie AS build
RUN cargo install agent-framework-rust-devui --version {version} --locked

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=build /usr/local/cargo/bin/devui /usr/local/bin/devui
WORKDIR /app

# DevUI builds the image from a copy of this folder without `.env`, keys and `.git`. For a build by hand, name them in `.dockerignore`.
COPY . /app/entity/

ENV PORT=8080
EXPOSE 8080
USER nobody

# Start DevUI. Each request needs the token, which the server reads from the environment.
CMD ["devui", "/app/entity", "--mode", "{mode}", "--host", "0.0.0.0", "--port", "8080"{allowed}]
"#,
        version = env!("CARGO_PKG_VERSION"),
        mode = mode.as_str(),
    )
}

/// Writes the file into the folder of the entity.
///
/// A file that the developer wrote stays as it is, so also a program with its own agents can go to the cloud. Its server must listen
/// on port 8080 and read `DEVUI_AUTH_TOKEN`.
///
/// The definition may read these variables of the app.
///
/// # Errors
///
/// The folder cannot be written, or the name is a link to another place.
pub fn write_dockerfile(folder: &Path, mode: Mode, variables: &[String]) -> Result<PathBuf> {
    let failed = |error: std::io::Error| {
        let text = "The Dockerfile cannot be written.";
        Error::new(ErrorKind::Storage, text).with_source(error)
    };
    let file = folder.join("Dockerfile");
    match fs::symlink_metadata(&file) {
        Ok(facts) if !facts.is_file() => {
            let text = "The Dockerfile of this entity is a link or a folder.";
            return Err(Error::new(ErrorKind::Storage, text));
        }
        Ok(_) => {
            let old = fs::read(&file).map_err(failed)?;
            if !old.starts_with(MARK.as_bytes()) {
                tracing::info!("the entity has its own Dockerfile");
                return Ok(file);
            }
        }
        Err(error) if error.kind() == IoKind::NotFound => {}
        Err(error) => return Err(failed(error)),
    }
    fs::write(&file, text(mode, variables)).map_err(failed)?;
    Ok(file)
}
