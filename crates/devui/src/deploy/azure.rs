//! Calls the programs `az` and `docker`.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_hosting::Outlet;
use agent_framework_program::{Launcher, Program, ProgramCommand, end, variables};
use agent_framework_transport::LineReader;
use serde_json::Value;
use tokio::io::AsyncReadExt as _;
use tokio::time::timeout;

use super::config::{DeploymentConfig, environment_name, missing_providers};
use super::event;
use super::output::{Note, address_of, note, redact};

/// The longest silence of a program.
const SILENCE: Duration = Duration::from_mins(10);
/// How many lines an error shows.
const LAST_LINES: usize = 10;
/// The most bytes of an answer that somebody reads as a whole.
const LONGEST_ANSWER: usize = 1024 * 1024;

pub(super) fn failed(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::Agent, text)
}

fn too_slow() -> Error {
    failed("Azure deployment timed out after 10 minutes. Please check Azure portal for status.")
}

/// Starts the programs of a deployment.
#[derive(Clone)]
pub(super) struct Azure(pub Arc<dyn Launcher>);

impl Azure {
    async fn start(&self, program: &str, arguments: &[&str]) -> Result<Program> {
        // The programs write their messages to the second output. Here they come in one stream with the first one, or else they would
        // go to the terminal, also with the token. The shell gets the arguments as they are and reads none of them.
        let mut command = ProgramCommand::new("/bin/sh");
        let fixed = ["-c", r#"exec "$0" "$@" 2>&1"#, program];
        let all = fixed.iter().chain(arguments);
        command.arguments = all.map(|text| (*text).to_owned()).collect();
        command.environment = variables(|name| {
            let starts = ["AZURE_", "ARM_", "DOCKER_"];
            starts.iter().any(|start| name.starts_with(start))
        });
        self.0.launch(command).await
    }

    /// Runs a program to its end and gives what it wrote. Without a good end there is no text.
    async fn ask(&self, program: &str, arguments: &[&str]) -> std::result::Result<String, String> {
        let program = self.start(program, arguments).await;
        let mut program = program.map_err(|error| error.to_string())?;
        // A program that asks a question gets no answer.
        drop(program.input);
        let mut text = Vec::new();
        let limit = u64::try_from(LONGEST_ANSWER).unwrap_or(u64::MAX);
        let mut output = program.output.take(limit);
        let read = timeout(SILENCE, output.read_to_end(&mut text)).await;
        if !matches!(read, Ok(Ok(_))) || text.len() >= LONGEST_ANSWER {
            end(program.running.as_mut()).await;
            return Err("it gave no answer".to_owned());
        }
        let code = timeout(SILENCE, program.running.wait()).await;
        let text = String::from_utf8_lossy(&text).trim().to_owned();
        if code.ok().flatten() == Some(0) {
            Ok(text)
        } else {
            Err(text)
        }
    }

    /// Looks for everything that a deployment needs.
    pub async fn check(&self) -> Result<()> {
        let checks: [(&str, &[&str], &str); 3] = [
            (
                "az",
                &["--version"],
                "Azure CLI not found. Install from: https://learn.microsoft.com/cli/azure/install-azure-cli",
            ),
            (
                "docker",
                &["--version"],
                "Docker not found. Install from: https://www.docker.com/get-started",
            ),
            (
                "az",
                &["account", "show"],
                "Not authenticated with Azure. Run: az login",
            ),
        ];
        for (program, arguments, text) in checks {
            self.ask(program, arguments)
                .await
                .map_err(|_| failed(text))?;
        }
        let query = "[?registrationState=='Registered'].namespace";
        let arguments = ["provider", "list", "--query", query, "--output", "json"];
        let Ok(providers) = self.ask("az", &arguments).await else {
            tracing::warn!("the list of resource providers cannot be read");
            return Ok(());
        };
        let missing = missing_providers(&providers);
        if missing.is_empty() {
            return Ok(());
        }
        let commands = missing
            .iter()
            .map(|name| format!("az provider register -n {name} --wait"));
        Err(failed(format!(
            "Required Azure resource providers not registered: {}\n\nRegister them by running:\n{}\n\nThis is a one-time setup per Azure \
             subscription.",
            missing.join(", "),
            commands.collect::<Vec<_>>().join("\n"),
        )))
    }

    /// The first environment for apps in the resource group.
    async fn environment(&self, resource_group: &str) -> Option<String> {
        let arguments = [
            "containerapp",
            "env",
            "list",
            "--resource-group",
            resource_group,
            "--query",
            "[0].name",
            "--output",
            "tsv",
        ];
        if let Ok(text) = self.ask("az", &arguments).await {
            environment_name(&text)
        } else {
            tracing::warn!("the environments for apps cannot be read");
            None
        }
    }

    /// Builds the image and starts the app. The answer is its address.
    pub async fn deploy(
        &self,
        config: &DeploymentConfig,
        folder: &str,
        token: &str,
        out: &Outlet<Value>,
    ) -> Result<String> {
        let environment = self.environment(&config.resource_group).await;
        let place = match &environment {
            // This needs no right to make an environment.
            Some(name) => ["--environment", name],
            None => ["--location", &config.region],
        };
        let variable = format!("DEVUI_AUTH_TOKEN={token}");
        let mut arguments = vec!["containerapp", "up", "--name", &config.app_name];
        arguments.extend(["--resource-group", &config.resource_group]);
        arguments.extend(place);
        arguments.extend(["--source", folder, "--env-vars", &variable]);
        arguments.extend(["--ingress", "external", "--target-port", "8080"]);
        let shown = redact(&arguments.join(" "), token);
        // Safe in a log: `shown` has the names that the developer gave to the resources, and `redact` took the token out.
        tracing::info!("Running: az {shown}");

        let mut program = self.start("az", &arguments).await?;
        drop(program.input);
        let mut last = VecDeque::new();
        let mut address = None;
        let mut lines = LineReader::default();
        let mut part = vec![0; 8192];
        loop {
            let Ok(read) = timeout(SILENCE, program.output.read(&mut part)).await else {
                end(program.running.as_mut()).await;
                return Err(too_slow());
            };
            let bytes = part.get(..read.unwrap_or_default()).unwrap_or_default();
            let mut new = Vec::new();
            let mut keep = |line: &[u8]| {
                let line = redact(String::from_utf8_lossy(line).trim(), token);
                new.extend((!line.is_empty()).then_some(line));
            };
            if bytes.is_empty() {
                lines.finish(&mut keep);
            } else if let Err(error) = lines.read(bytes, &mut keep) {
                end(program.running.as_mut()).await;
                return Err(failed(format!("Azure deployment failed: {error}")));
            }
            for line in new {
                tracing::debug!("az: {line}");
                if let Some(note) = note(&line, &config.resource_group) {
                    let (kind, text) = match note {
                        Note::Progress(text) => ("deploy.progress", text),
                        Note::Error(text) => ("deploy.error", text),
                    };
                    out.send(event(kind, &text)).await;
                }
                if address.is_none() {
                    address = address_of(&line, &config.app_name);
                }
                last.push_back(line);
                if last.len() > LAST_LINES {
                    last.pop_front();
                }
            }
            if bytes.is_empty() {
                break;
            }
        }
        let code = timeout(SILENCE, program.running.wait()).await;
        if code.map_err(|_| too_slow())? != Some(0) {
            let last = last.make_contiguous().join("\n");
            return Err(failed(format!("Azure deployment failed:\n{last}")));
        }
        address.ok_or_else(|| {
            failed(
                "Could not extract deployment URL from Azure CLI output. The deployment may have succeeded - check the Azure portal for \
                 your container app URL.",
            )
        })
    }

    /// Deletes the app.
    pub async fn delete(&self, app_name: &str, resource_group: &str) -> Result<()> {
        let mut arguments = vec!["containerapp", "delete", "--name", app_name];
        arguments.extend(["--resource-group", resource_group, "--yes"]);
        let deleted = self.ask("az", &arguments).await;
        deleted.map(|_| ()).map_err(|text| {
            // The start of the text has the reason. The rest can be long.
            let text: String = text.chars().take(2000).collect();
            failed(format!("Deployment deletion failed: {text}"))
        })
    }
}
