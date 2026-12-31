//! The collections of one server.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_transport::Transport;
use agent_framework_types::{JsonMap, Result};
use agent_framework_vectors::store::{RawCollection, VectorStore};
use agent_framework_vectors::{Definition, read_options};

use crate::client::{Client, check_name};
use crate::collection::QdrantCollection;
use crate::options::{TimeoutOption, no_options};
use crate::{QdrantSettings, schema};

/// The collections of one Qdrant server. A clone uses the same connection.
#[derive(Debug, Clone)]
pub struct QdrantStore {
    client: Client,
}

impl QdrantStore {
    /// Connects to a server. It sends nothing yet.
    ///
    /// # Errors
    ///
    /// The address is not a URL, the key cannot be a header, or the TLS library does not start.
    pub fn connect(settings: &QdrantSettings) -> Result<Self> {
        let client = Client::connect(settings)?;
        Ok(Self { client })
    }

    /// Uses a transport of the program. It knows the address, the key and the retries.
    pub fn over(transport: impl Transport + 'static) -> Self {
        let client = Client::over(Arc::new(transport));
        Self { client }
    }
}

impl VectorStore for QdrantStore {
    fn collection(
        &self,
        name: &str,
        definition: Arc<Definition>,
    ) -> Result<Arc<dyn RawCollection>> {
        check_name(name)?;
        let capabilities = schema::capabilities();
        capabilities.check(&definition)?;
        schema::check(&definition)?;
        Ok(Arc::new(QdrantCollection {
            client: self.client.clone(),
            name: name.to_owned(),
            definition,
            capabilities,
        }))
    }

    fn list_collections<'a>(
        &'a self,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<String>>> {
        Box::pin(async move {
            no_options(provider_options)?;
            Ok(self.client.names().await?)
        })
    }

    fn collection_exists<'a>(
        &'a self,
        name: &'a str,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            no_options(provider_options)?;
            check_name(name)?;
            Ok(self.client.exists(name).await?)
        })
    }

    fn delete_collection<'a>(
        &'a self,
        name: &'a str,
        provider_options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let options: TimeoutOption = read_options(provider_options)?;
            check_name(name)?;
            self.client.delete(name, options.timeout).await
        })
    }
}
