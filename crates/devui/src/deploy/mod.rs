//! Puts a folder with definitions into the cloud, as an app with this server.
//!
//! The work is done by the programs `az` and `docker` of the developer, with the account that is signed in there.

mod azure;
mod config;
mod dockerfile;
mod output;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use agent_framework_core::telemetry::error_name;
use agent_framework_core::types::Result;
use agent_framework_core::{StopToken, types};
use agent_framework_hosting::{Outlet, Work};
use agent_framework_program::{ChildLauncher, Launcher};
use agent_framework_transport::iso_time;
use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;

pub use config::DeploymentConfig;
pub use dockerfile::write_dockerfile;
pub use output::redact;

use self::azure::{Azure, failed};
use crate::access::new_token;

/// The most deployments in the list. Then the oldest one goes.
const MOST: usize = 1000;

/// What the server knows about a deployment. The token is not in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Deployment {
    /// The id in its address.
    pub id: String,
    /// The entity.
    pub entity_id: String,
    /// The resource group.
    pub resource_group: String,
    /// The name of the app.
    pub app_name: String,
    /// The region.
    pub region: String,
    /// The address, when the app runs.
    pub url: String,
    /// `deploying`, `deployed` or `failed`.
    pub status: &'static str,
    /// The time of the start.
    pub created_at: String,
    /// Why it failed.
    pub error: Option<String>,
}

type Rows = Arc<Mutex<Vec<Deployment>>>;

/// The deployments since the start of the server.
#[derive(Clone)]
pub struct Deployments {
    azure: Azure,
    rows: Rows,
}

impl Default for Deployments {
    fn default() -> Self {
        Self::with_launcher(Arc::new(ChildLauncher))
    }
}

impl std::fmt::Debug for Deployments {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Deployments")
            .field("rows", &self.rows().len())
            .finish_non_exhaustive()
    }
}

/// One event for the screen.
fn event(kind: &str, message: &str) -> Value {
    json!({ "type": kind, "message": message, "url": null, "auth_token": null })
}

impl Deployments {
    /// Starts the programs in another way, for example in a test.
    #[must_use]
    pub fn with_launcher(launcher: Arc<dyn Launcher>) -> Self {
        Self {
            azure: Azure(launcher),
            rows: Rows::default(),
        }
    }

    fn rows(&self) -> MutexGuard<'_, Vec<Deployment>> {
        self.rows.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts a deployment of this folder. The last event has the address and the token of the app, and nobody can read the token
    /// again. When nobody reads the events any more, the deployment stops.
    ///
    /// # Errors
    ///
    /// Azure does not know such a name.
    pub fn deploy(&self, config: DeploymentConfig, folder: &Path) -> Result<Work<Value>> {
        config.check()?;
        let id = Uuid::new_v4().to_string();
        let mut rows = self.rows();
        if rows.len() >= MOST {
            rows.remove(0);
        }
        rows.push(Deployment {
            id: id.clone(),
            entity_id: config.entity_id.clone(),
            resource_group: config.resource_group.clone(),
            app_name: config.app_name.clone(),
            region: config.region.clone(),
            url: String::new(),
            status: "deploying",
            created_at: iso_time(SystemTime::now(), 6),
            error: None,
        });
        drop(rows);
        let (all, folder, stop) = (self.clone(), folder.to_owned(), StopToken::new());
        Ok(Work::start(stop.clone(), move |out| {
            all.follow(id, config, folder, stop, out)
        }))
    }

    /// Runs a deployment until its end, or until nobody reads it.
    async fn follow(
        self,
        id: String,
        config: DeploymentConfig,
        folder: PathBuf,
        stop: StopToken,
        out: Outlet<Value>,
    ) {
        let done = tokio::select! {
            _ = stop.stopped() => {
                let text = "Nobody reads the events any more, so the deployment stopped.";
                Err(failed(text))
            }
            done = self.run(&config, &folder, &out) => done,
        };
        out.send(self.end(&id, done)).await;
    }

    async fn run(
        &self,
        config: &DeploymentConfig,
        folder: &Path,
        out: &Outlet<Value>,
    ) -> Result<(String, String)> {
        let tell = |kind: &'static str, text: &str| out.send(event(kind, text));
        let text = "Checking prerequisites (Azure CLI, Docker, authentication)...";
        tell("deploy.validating", text).await;
        self.azure.check().await?;
        let text = "Generating Dockerfile with authentication enabled...";
        tell("deploy.dockerfile", text).await;
        write_dockerfile(folder, config.mode)?;
        let text = "Generating secure authentication token...";
        tell("deploy.token", text).await;
        let token = new_token();
        let text = "Checking for existing Container App Environment...";
        tell("deploy.environment", text).await;
        let text = format!("Deploying to Azure Container Apps ({})...", config.region);
        tell("deploy.building", &text).await;
        let folder = folder.to_str().ok_or_else(|| {
            types::Error::new(
                types::ErrorKind::InvalidValue,
                "The path of the entity has letters that no program understands.",
            )
        })?;
        let deployed = self.azure.deploy(config, folder, token.expose(), out);
        Ok((deployed.await?, token.expose().to_owned()))
    }

    /// Writes down how it ended, and gives the last event.
    fn end(&self, id: &str, done: Result<(String, String)>) -> Value {
        let mut rows = self.rows();
        let mut row = rows.iter_mut().find(|row| row.id == id);
        match done {
            Ok((url, token)) => {
                if let Some(row) = &mut row {
                    row.url.clone_from(&url);
                    row.status = "deployed";
                }
                tracing::info!(deployment_id = id, "a deployment is ready");
                let text = format!("Deployment successful! URL: {url}");
                json!({ "type": "deploy.completed", "message": text, "url": url, "auth_token": token })
            }
            Err(error) => {
                let name = error_name(&error);
                tracing::error!(deployment_id = id, error = name, "a deployment failed");
                let error = error.to_string();
                if let Some(row) = &mut row {
                    row.error = Some(error.clone());
                    row.status = "failed";
                }
                event("deploy.failed", &format!("Deployment failed: {error}"))
            }
        }
    }

    /// All deployments, or the ones of one entity.
    #[must_use]
    pub fn list(&self, entity_id: Option<&str>) -> Vec<Deployment> {
        let rows = self.rows();
        let is_wanted = |row: &&Deployment| entity_id.is_none_or(|id| row.entity_id == id);
        rows.iter().filter(is_wanted).cloned().collect()
    }

    /// One deployment.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<Deployment> {
        self.rows().iter().find(|row| row.id == id).cloned()
    }

    /// Deletes the app in the cloud, and then its entry here.
    ///
    /// # Errors
    ///
    /// There is no deployment with this id, or Azure did not delete the app. Then the entry stays.
    pub async fn delete(&self, id: &str) -> Result<()> {
        let row = self
            .get(id)
            .ok_or_else(|| failed(format!("Deployment {id} not found")))?;
        self.azure
            .delete(&row.app_name, &row.resource_group)
            .await?;
        self.rows().retain(|row| row.id != id);
        Ok(())
    }
}
