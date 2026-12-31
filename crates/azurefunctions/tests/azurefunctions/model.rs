//! An app with one agent of the framework and a model that is only a list of answers.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_azurefunctions::{AppSettings, Configure};
use agent_framework_core::Agent;
use agent_framework_durable::AddressVersion;
use agent_framework_durable::durabletask::EntityId;
use agent_framework_durable::durabletask::wire::EntityBatchResult;
use agent_framework_testkit::{FakeClient, in_time};
use serde_json::{Value, json};

use crate::host::{Host, app_with, outcome};

/// One conversation of the agent. All that a new program knows is its saved state.
pub struct Talk {
    host: Host,
    entity: EntityId,
    pub client: FakeClient,
    pub saved: Option<String>,
}

impl Talk {
    /// `address` is the address of the entity, for example `@dafx-assistant@key`.
    pub fn new(
        client: FakeClient,
        name: &str,
        address: &str,
        address_version: AddressVersion,
        configure: Configure,
    ) -> Self {
        let agent = ChatAgent::builder(client.clone())
            .name(name)
            .build()
            .unwrap();
        let settings = AppSettings {
            configure: Some(configure),
            address_version,
            ..AppSettings::default()
        };
        Self {
            host: Host::new(app_with(settings, [Arc::new(agent) as Arc<dyn Agent>])),
            entity: address.parse().unwrap(),
            client,
            saved: None,
        }
    }

    pub fn with_state(mut self, state: Option<&Value>) -> Self {
        self.saved = state.map(Value::to_string);
        self
    }

    /// One operation. The host saves the state that comes back.
    pub async fn call(&mut self, operation: &str, input: Option<&Value>) -> Result<Value, String> {
        let state = self.saved.as_deref();
        let work = self.host.operation(&self.entity, operation, input, state);
        let batch: EntityBatchResult = in_time(work).await;
        let result = outcome(&batch).map_err(|(_, text)| text);
        self.saved = batch.entity_state;
        result
    }

    pub async fn run(&mut self, text: &str, turn: &str) -> Result<Value, String> {
        let request = json!({"message": text, "correlationId": turn});
        self.call("run", Some(&request)).await
    }

    pub fn state(&self) -> Value {
        serde_json::from_str(self.saved.as_deref().unwrap()).unwrap()
    }

    /// An operation that must fail before it changes or asks anything. Gives the text of the error.
    pub async fn refused(&mut self, operation: &str, input: Option<&Value>) -> String {
        let (saved, calls) = (self.saved.clone(), self.client.calls());
        let error = self.call(operation, input).await.unwrap_err();
        assert_eq!((&self.saved, self.client.calls()), (&saved, calls));
        error
    }
}
