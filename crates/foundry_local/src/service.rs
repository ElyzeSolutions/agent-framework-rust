//! What the client needs from Foundry Local.

use std::fmt;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};

/// The manager of Foundry Local in this process: it has the catalogs and the web service.
///
/// All clients share it, so it lives as long as the last one. It must free its models when it is dropped.
pub trait LocalService: Send + Sync {
    /// The addresses of the web service. The list is empty when the service does not run.
    ///
    /// # Errors
    ///
    /// Foundry Local cannot say it.
    fn urls(&self) -> Result<Vec<String>>;

    /// Starts the web service.
    fn start(&self) -> BoxFuture<'_, Result<()>>;

    /// Stops the web service.
    fn stop(&self) -> BoxFuture<'_, Result<()>>;

    /// Finds a model by its short name, for example `phi-4-mini`. It has one variant for each kind of processor.
    fn model<'a>(
        &'a self,
        catalog: Catalog,
        alias: &'a str,
    ) -> BoxFuture<'a, Result<Option<Arc<dyn LocalModel>>>>;

    /// Finds one variant of a model by its complete id, for example `Phi-4-mini-instruct-generic-cpu:5`.
    fn variant<'a>(
        &'a self,
        catalog: Catalog,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Arc<dyn LocalModel>>>>;
}

/// A model in a catalog.
///
/// The client runs a download and the loading to the end, also when nobody waits for the answer any more.
pub trait LocalModel: Send + Sync {
    /// The id of the variant that Foundry Local chose.
    fn id(&self) -> &str;

    /// The processor that this variant is for. `None` when the catalog does not say it.
    fn device(&self) -> Option<Device>;

    /// All variants. A model that is a variant itself gives only itself.
    fn variants(&self) -> Vec<Arc<dyn LocalModel>>;

    /// Whether the model is in the memory and can answer.
    fn is_loaded(&self) -> BoxFuture<'_, Result<bool>>;

    /// Downloads the model. It does nothing when the files are on this computer already.
    fn download(&self, settings: Download) -> BoxFuture<'_, Result<()>>;

    /// Loads the model into the memory.
    fn load(&self) -> BoxFuture<'_, Result<()>>;
}

/// How a download tells about itself, and how to end it.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct Download {
    /// Gets the progress from 0 to 100. It can run on another thread.
    pub progress: Option<Arc<dyn Fn(f64) + Send + Sync>>,
    /// `true` ends the download with an error.
    pub cancel: Option<Arc<AtomicBool>>,
}

impl fmt::Debug for Download {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Download")
            .field("has_progress", &self.progress.is_some())
            .field("cancel", &self.cancel)
            .finish()
    }
}

/// Where the client looks for its model.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Catalog {
    /// The models that everybody can download.
    #[default]
    Public,
    /// The models that the program registered itself.
    Local,
}

impl FromStr for Catalog {
    type Err = Error;

    fn from_str(name: &str) -> Result<Self> {
        match name {
            "public" => Ok(Self::Public),
            "local" => Ok(Self::Local),
            _ => Err(wrong("The catalog must be 'public' or 'local'.")),
        }
    }
}

/// The processor that a variant of a model is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Device {
    /// The usual processor.
    Cpu,
    /// The processor for graphics.
    Gpu,
    /// The processor for neural networks.
    Npu,
}

impl Device {
    /// The name in the catalogs.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Gpu => "GPU",
            Self::Npu => "NPU",
        }
    }
}

impl FromStr for Device {
    type Err = Error;

    fn from_str(name: &str) -> Result<Self> {
        let all = [Self::Cpu, Self::Gpu, Self::Npu];
        let found = all.into_iter().find(|device| device.as_str() == name);
        found.ok_or_else(|| wrong("The device must be 'CPU', 'GPU' or 'NPU'."))
    }
}

pub(crate) fn wrong(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
