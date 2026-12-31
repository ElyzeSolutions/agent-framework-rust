//! Finds the client for the model of a definition.

use std::cell::Cell;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{ChatClient, Secret};

use super::{AgentFactory, failure};
use crate::definition::{ConnectionDefinition, ConnectionKind, ModelDefinition};

/// What a definition says about the client that it needs. The function of a provider reads it.
///
/// It remembers what the function read. A key or an address that nobody read is an error, because the client would call another service
/// than the definition says, or call it without its key.
pub struct ClientRequest {
    provider: String,
    model: String,
    connection: Option<ConnectionDefinition>,
    has_read_endpoint: Cell<bool>,
    has_read_key: Cell<bool>,
}

impl ClientRequest {
    /// The name of the provider, as the program registered it.
    #[must_use]
    pub fn provider(&self) -> &str {
        &self.provider
    }

    /// The model.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.model
    }

    /// The address of the service, when the definition or its connection has one.
    ///
    /// A definition from outside can name any server. Never send a key of the program there before you checked the address.
    #[must_use]
    pub fn endpoint(&self) -> Option<&str> {
        self.has_read_endpoint.set(true);
        self.connection.as_ref()?.kind.endpoint()
    }

    /// The key for the service, when the definition or its connection has one.
    #[must_use]
    pub fn key(&self) -> Option<&Secret> {
        self.has_read_key.set(true);
        self.find_key()
    }

    fn find_key(&self) -> Option<&Secret> {
        match &self.connection.as_ref()?.kind {
            ConnectionKind::ApiKey { key, .. } => key.as_ref().filter(|key| !key.is_empty()),
            _ => None,
        }
    }

    /// Checks that nothing was ignored.
    fn finish(&self) -> Result<()> {
        let kind = if !self.has_read_key.get() && self.find_key().is_some() {
            "API key-based"
        } else if !self.has_read_endpoint.get() && self.endpoint().is_some() {
            "endpoint-based"
        } else {
            return Ok(());
        };
        let name = &self.provider;
        Err(failure(format!(
            "{name} does not support {kind} model connections."
        )))
    }
}

impl fmt::Debug for ClientRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientRequest")
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field("connection", &self.connection)
            .finish_non_exhaustive()
    }
}

impl AgentFactory {
    /// The client for a model, and the name of the model when the client may have another one.
    pub(super) fn client_for(
        &self,
        model: Option<&ModelDefinition>,
    ) -> Result<(Arc<dyn ChatClient>, Option<String>)> {
        let Some(model) = model else {
            let client = self.client.clone().ok_or_else(|| {
                failure(
                    "ChatClient must be provided to create agent from PromptAgent, alternatively define a model in the PromptAgent.",
                )
            })?;
            return Ok((client, None));
        };
        let provider = match (&model.provider, &model.api_type) {
            (Some(provider), Some(api_type)) => format!("{provider}.{api_type}"),
            (Some(provider), None) => provider.clone(),
            (None, Some(api_type)) => format!("{}.{api_type}", self.default_provider),
            (None, None) => self.default_provider.clone(),
        };
        let make = self.providers.get(&provider);
        let is_named = model.provider.is_some() || model.api_type.is_some();
        if make.is_none() && (is_named || self.client.is_none()) {
            // Without a model, a client of the program is what is missing, not a provider.
            if is_named || model.id.is_some() {
                return Err(failure(format!("Unsupported provider type: {provider}")));
            }
        }
        let connection = self.resolve(model.connection.as_ref())?;
        if let (Some(id), Some(make)) = (&model.id, make) {
            let request = ClientRequest {
                provider,
                model: id.clone(),
                connection,
                has_read_endpoint: Cell::default(),
                has_read_key: Cell::default(),
            };
            let client = make(&request)?;
            request.finish()?;
            return Ok((client, Some(id.clone())));
        }
        let client = self.client.clone().ok_or_else(|| {
            failure(
                "ChatClient must be provided to create agent from PromptAgent, or define model.id in the PromptAgent.",
            )
        })?;
        Ok((client, model.id.clone()))
    }

    /// The connection itself, or the one of the program that it names.
    fn resolve(
        &self,
        connection: Option<&ConnectionDefinition>,
    ) -> Result<Option<ConnectionDefinition>> {
        let Some(connection) = connection else {
            return Ok(None);
        };
        let ConnectionKind::Reference { name, .. } = &connection.kind else {
            return Ok(Some(connection.clone()));
        };
        let wrong = |text: String| Error::new(ErrorKind::InvalidValue, text);
        if self.connections.is_empty() {
            let text = "Connections must be provided to resolve ReferenceConnection";
            return Err(wrong(text.to_owned()));
        }
        let name = name.as_deref().unwrap_or("None");
        let found = self.connections.get(name).cloned();
        found.map(Some).ok_or_else(|| {
            wrong(format!(
                "ReferenceConnection with name {name} not found in provided connections."
            ))
        })
    }
}
