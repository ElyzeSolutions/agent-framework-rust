//! Foundry Local through the SDK of Microsoft.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use foundry_local_sdk::{
    CatalogType, DeviceType, FoundryLocalConfig, FoundryLocalError, FoundryLocalManager, Model,
};

use crate::{Catalog, Device, Download, LocalModel, LocalService};

/// The manager of the SDK. The process has only one: a second call of [`create`](Self::create) gives the same manager while the first one
/// lives, and then its settings do not count.
#[derive(Clone)]
pub struct SdkService(Arc<FoundryLocalManager>);

/// The service with the usual settings.
pub(crate) async fn usual() -> Result<Arc<dyn LocalService>> {
    let config = FoundryLocalConfig::new("agent-framework");
    // It loads the native library.
    let work = tokio::task::spawn_blocking(|| SdkService::create(config));
    let service = work.await.map_err(|error| {
        let text = "The start of Foundry Local did not come to its end.";
        Error::new(ErrorKind::ChatClient, text).with_source(error)
    })??;
    Ok(Arc::new(service))
}

impl SdkService {
    /// Starts Foundry Local with these settings. It blocks the thread while it loads the native library.
    ///
    /// # Errors
    ///
    /// The native library is not on this computer, or it refuses a setting.
    pub fn create(config: FoundryLocalConfig) -> Result<Self> {
        let manager = FoundryLocalManager::create(config).map_err(failed)?;
        Ok(Self(manager))
    }

    /// The manager, for example to list the models.
    #[must_use]
    pub fn manager(&self) -> &Arc<FoundryLocalManager> {
        &self.0
    }

    async fn find(
        &self,
        catalog: Catalog,
        name: &str,
        is_variant: bool,
    ) -> Result<Option<Arc<dyn LocalModel>>> {
        let local;
        let catalog = match catalog {
            Catalog::Public => self.0.catalog(),
            Catalog::Local => {
                local = self.0.get_catalog(CatalogType::Local).map_err(failed)?;
                &local
            }
        };
        // The SDK says that a model is missing with an error, and it names the models that exist.
        let model = if is_variant {
            catalog.get_model_variant(name).await
        } else {
            catalog.get_model(name).await
        };
        Ok(Some(Arc::new(SdkModel(model.map_err(failed)?))))
    }
}

impl fmt::Debug for SdkService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SdkService").finish_non_exhaustive()
    }
}

impl LocalService for SdkService {
    fn urls(&self) -> Result<Vec<String>> {
        self.0.urls().map_err(failed)
    }

    fn start(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async { self.0.start_web_service().await.map_err(failed) })
    }

    fn stop(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async { self.0.stop_web_service().await.map_err(failed) })
    }

    fn model<'a>(
        &'a self,
        catalog: Catalog,
        alias: &'a str,
    ) -> BoxFuture<'a, Result<Option<Arc<dyn LocalModel>>>> {
        Box::pin(self.find(catalog, alias, false))
    }

    fn variant<'a>(
        &'a self,
        catalog: Catalog,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Arc<dyn LocalModel>>>> {
        Box::pin(self.find(catalog, id, true))
    }
}

struct SdkModel(Arc<Model>);

impl LocalModel for SdkModel {
    fn id(&self) -> &str {
        self.0.id()
    }

    fn device(&self) -> Option<Device> {
        let device = self.0.info().ok()?.runtime?.device_type;
        match device {
            DeviceType::CPU => Some(Device::Cpu),
            DeviceType::GPU => Some(Device::Gpu),
            DeviceType::NPU => Some(Device::Npu),
            DeviceType::Invalid => None,
        }
    }

    fn variants(&self) -> Vec<Arc<dyn LocalModel>> {
        let variants = self.0.variants().into_iter();
        variants
            .map(|model| Arc::new(Self(model)) as Arc<dyn LocalModel>)
            .collect()
    }

    fn is_loaded(&self) -> BoxFuture<'_, Result<bool>> {
        Box::pin(async { self.0.is_loaded().await.map_err(failed) })
    }

    fn download(&self, settings: Download) -> BoxFuture<'_, Result<()>> {
        Box::pin(async {
            let mut download = self.0.download_builder();
            if let Some(progress) = settings.progress {
                download = download.progress(move |percent| progress(percent));
            }
            if let Some(cancel) = settings.cancel {
                download = download.cancel(cancel);
            }
            download.run().await.map_err(failed)
        })
    }

    fn load(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async { self.0.load().await.map_err(failed) })
    }
}

fn failed(error: FoundryLocalError) -> Error {
    let kind = match &error {
        FoundryLocalError::Validation { .. } | FoundryLocalError::InvalidConfiguration { .. } => {
            ErrorKind::InvalidValue
        }
        _ => ErrorKind::ChatClient,
    };
    Error::new(kind, format!("Foundry Local failed: {error}")).with_source(error)
}
