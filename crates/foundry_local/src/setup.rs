//! Finds the service and the model, and prepares the model.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use tokio::sync::Mutex;
use tracing::Instrument as _;

use crate::service::wrong;
use crate::{Catalog, Device, Download, LocalModel, LocalService};

/// Foundry Local is one service for the whole process, so only one client changes it at a time.
static SETUP: Mutex<()> = Mutex::const_new(());

/// Runs work that changes the service, alone and to its end.
///
/// Native work goes on when its caller is gone. So it keeps the lock, and the next client does not start the same work beside it.
pub(crate) async fn run_alone<T: Send + 'static>(
    work: impl Future<Output = Result<T>> + Send + 'static,
) -> Result<T> {
    // A caller that goes away while it waits here has started nothing.
    let guard = SETUP.lock().await;
    let work = async move {
        let result = work.await;
        drop(guard);
        result
    };
    let result = tokio::spawn(work.in_current_span()).await;
    result.map_err(|error| {
        let text = "The preparation of Foundry Local did not come to its end.";
        Error::new(ErrorKind::ChatClient, text).with_source(error)
    })?
}

/// Makes a service when the program gave none.
pub(crate) type Opener =
    Box<dyn FnOnce() -> BoxFuture<'static, Result<Arc<dyn LocalService>>> + Send>;

/// What a client is looking for.
pub(crate) struct Wanted {
    pub(crate) name: String,
    pub(crate) catalog: Catalog,
    pub(crate) device: Option<Device>,
    pub(crate) download: Download,
    /// The client may start the service.
    pub(crate) starts_service: bool,
    /// The model is loaded now, and not with the first request.
    pub(crate) prepares_now: bool,
}

/// Finds everything and makes the client with `connect`, which gets the address and the model.
///
/// When something fails, a web service that was started here is stopped again. Other clients can use one that ran before.
pub(crate) async fn set_up<T>(
    service: &dyn LocalService,
    wanted: &Wanted,
    connect: impl FnOnce(String, Arc<dyn LocalModel>) -> Result<T> + Send,
) -> Result<T> {
    let mut has_started = false;
    let work = async {
        let address = address(service, wanted, &mut has_started).await?;
        let model = find(service, wanted).await?;
        if wanted.prepares_now {
            prepare(model.as_ref(), &wanted.download).await?;
        }
        connect(address, model)
    };
    let result = work.await;
    if result.is_err()
        && has_started
        && let Err(error) = service.stop().await
    {
        tracing::warn!(kind = ?error.kind(), "cannot stop the web service of Foundry Local after a failed start");
    }
    result
}

/// Downloads and loads a model.
pub(crate) async fn prepare(model: &dyn LocalModel, download: &Download) -> Result<()> {
    model.download(download.clone()).await?;
    model.load().await
}

/// The address of the API for this catalog.
async fn address(
    service: &dyn LocalService,
    wanted: &Wanted,
    has_started: &mut bool,
) -> Result<String> {
    let mut urls = service.urls()?;
    if urls.is_empty() {
        if !wanted.starts_service {
            return Err(wrong(
                "The web service of Foundry Local does not run, and the client must not start it.",
            ));
        }
        service.start().await?;
        *has_started = true;
        urls = service.urls()?;
    }
    let url = urls
        .first()
        .ok_or_else(|| wrong("The web service of Foundry Local did not provide a bound URL."))?;
    let path = match wanted.catalog {
        Catalog::Public => "",
        Catalog::Local => "/catalogs/local",
    };
    Ok(format!("{}{path}/v1", url.trim_end_matches('/')))
}

async fn find(service: &dyn LocalService, wanted: &Wanted) -> Result<Arc<dyn LocalModel>> {
    let (catalog, name) = (wanted.catalog, wanted.name.as_str());
    // Only the id of a variant has a version.
    let is_variant = name.contains(':');
    let found = if is_variant {
        service.variant(catalog, name).await?
    } else {
        service.model(catalog, name).await?
    };
    let found = match (found, wanted.device) {
        (None, _) => None,
        (Some(model), Some(device)) => {
            let variants = if is_variant {
                vec![model]
            } else {
                model.variants()
            };
            let mut variants = variants.into_iter();
            variants.find(|variant| variant.device() == Some(device))
        }
        // A download can change the variant that a short name stands for. So the client keeps the one of now.
        (Some(model), None) if !is_variant => service.variant(catalog, model.id()).await?,
        (model, None) => model,
    };
    found.ok_or_else(|| {
        let device = wanted.device.map(|device| format!(":{}", device.as_str()));
        let device = device.unwrap_or_default();
        wrong(format!(
            "Model with ID or alias '{name}{device}' not found in Foundry Local."
        ))
    })
}
