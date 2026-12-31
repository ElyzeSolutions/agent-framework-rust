use std::net::IpAddr;

use agent_framework_core::Environment;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_durable::names::public_request_id;
use agent_framework_durable::workflow::WorkflowPlace;

use crate::routes::{RoutePrefix, WorkflowRoutes};

/// The host of the app, for example `myapp.azurewebsites.net`. Azure sets it.
const HOST: &str = "WEBSITE_HOSTNAME";

/// The addresses that a step of a workflow sends to a person, for example in a mail with a question.
///
/// They have no key of a function: the person needs one, or a sign-in in front of the app.
#[derive(Debug, Clone)]
pub struct WorkflowLinks {
    workflow: String,
    instance: String,
    base: Option<String>,
    prefix: RoutePrefix,
    path: String,
    environment: Environment,
}

impl WorkflowLinks {
    /// The addresses of this run. For a workflow inside of another one, give the outermost run: only that one has an address.
    #[must_use]
    pub fn new(workflow: impl Into<String>, instance: impl Into<String>) -> Self {
        Self {
            workflow: workflow.into(),
            instance: instance.into(),
            base: None,
            prefix: RoutePrefix::of_this_app(),
            path: String::new(),
            environment: Environment::process(),
        }
    }

    /// The addresses for a question of this step. An executor reads the place with `ctx.values()?.get::<WorkflowPlace>()`. In a workflow
    /// inside of another one, they lead to the outermost run.
    #[must_use]
    pub fn of(place: &WorkflowPlace) -> Self {
        Self::new(place.workflow.as_str(), place.instance.as_str()).with_path(place.path.as_str())
    }

    /// The public address of the app, for example behind a gateway. Without it, `WEBSITE_HOSTNAME` counts.
    #[must_use]
    pub fn with_base_url(mut self, url: impl Into<String>) -> Self {
        self.base = Some(url.into());
        self
    }

    /// Another start of the routes than the one in `host.json`.
    #[must_use]
    pub fn with_prefix(mut self, prefix: RoutePrefix) -> Self {
        self.prefix = prefix;
        self
    }

    /// The way from the outermost workflow to this one: `{executor}~{number}~` for each step.
    #[must_use]
    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = path.into();
        self
    }

    /// Other environment variables than the ones of the process.
    #[must_use]
    pub fn with_environment(mut self, environment: Environment) -> Self {
        self.environment = environment;
        self
    }

    /// The server of the addresses, without a slash at its end.
    ///
    /// # Errors
    ///
    /// Nobody gave an address, and `WEBSITE_HOSTNAME` is not set.
    pub fn base_url(&self) -> Result<String> {
        if let Some(base) = self.base.as_deref().filter(|base| !base.is_empty()) {
            return Ok(base.trim_end_matches('/').to_owned());
        }
        let host = self.environment.get(HOST).unwrap_or_default();
        let host = host.trim().trim_end_matches('/');
        if host.is_empty() {
            let text = format!(
                "the address of the app is not known: set {HOST} (for a local run in local.settings.json) or give a base URL"
            );
            return Err(Error::new(ErrorKind::SettingNotFound, text));
        }
        if host.starts_with("http://") || host.starts_with("https://") {
            return Ok(host.to_owned());
        }
        let scheme = if is_this_machine(host) {
            "http"
        } else {
            "https"
        };
        Ok(format!("{scheme}://{host}"))
    }

    /// Where the person sends the answer to this question. Give the id as the step knows it.
    ///
    /// # Errors
    ///
    /// As [`Self::base_url`].
    pub fn respond(&self, request: &str) -> Result<String> {
        let request = format!("{}{}", self.path, public_request_id(request));
        Ok(self.routes()?.respond(&self.instance, &request))
    }

    /// Where a caller sees how far the run is.
    ///
    /// # Errors
    ///
    /// As [`Self::base_url`].
    pub fn status(&self) -> Result<String> {
        Ok(self.routes()?.status(&self.instance))
    }

    fn routes(&self) -> Result<WorkflowRoutes> {
        let base = self.base_url()?;
        Ok(WorkflowRoutes::new(&base, &self.prefix, &self.workflow))
    }
}

/// Whether this host, with or without a port, is the machine itself. Only there an address without TLS is right.
fn is_this_machine(host: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None if host.matches(':').count() == 1 => host.split(':').next().unwrap_or_default(),
        None => host,
    };
    // `func start` can show 0.0.0.0, too.
    let is_local = |ip: IpAddr| ip.is_loopback() || (ip.is_ipv4() && ip.is_unspecified());
    name.eq_ignore_ascii_case("localhost") || name.parse().is_ok_and(is_local)
}
