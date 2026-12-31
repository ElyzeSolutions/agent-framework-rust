//! The connection to the scheduler that the host gives.

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_durable::Scheduler;
use http::Uri;
use serde::Deserialize;
use tokio::sync::Mutex;

/// The connection to the last address. The host has one address, and a new one after it started again.
#[derive(Default)]
pub(super) struct Clients(Mutex<Option<(Address, Scheduler)>>);

/// The value of the input `durableClient`. It has more fields, and some of them are secrets. Nobody reads them here.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Binding {
    rpc_base_url: String,
    task_hub_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Address {
    port: u16,
    hub: String,
}

impl Clients {
    /// The scheduler of this input. Calls at the same time wait for one connection.
    pub(super) async fn of_binding(&self, binding: &str) -> Result<Scheduler> {
        let address = Address::read(binding)?;
        let mut last = self.0.lock().await;
        if let Some((_, scheduler)) = last.as_ref().filter(|(known, _)| *known == address) {
            return Ok(scheduler.clone());
        }
        let scheduler = Scheduler::emulator(address.port, &address.hub).await?;
        *last = Some((address, scheduler.clone()));
        Ok(scheduler)
    }
}

impl Address {
    fn read(binding: &str) -> Result<Self> {
        let wrong = |text: &str| Error::new(ErrorKind::Integration, text);
        // The text of the JSON error can have a part of the input.
        let binding: Binding = serde_json::from_str(binding)
            .map_err(|_| wrong("The input of the durable client cannot be read."))?;
        let uri = binding.rpc_base_url.parse::<Uri>();
        let uri = uri.map_err(|_| wrong("The address of the durable client is not valid."))?;
        let is_here = matches!(uri.host(), Some("127.0.0.1" | "localhost"));
        // The connection has no login and no encryption, so it must not leave the machine.
        let port = uri.port_u16().filter(|_| is_here);
        let port = port.ok_or_else(|| {
            wrong("The address of the durable client is not on this machine, or it has no port.")
        })?;
        Ok(Self {
            port,
            hub: binding.task_hub_name,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Address;

    fn read(url: &str) -> Option<Address> {
        let binding = serde_json::json!({
            "rpcBaseUrl": url, "taskHubName": "Hub", "requiredQueryStringParameters": "code=secret",
        });
        Address::read(&binding.to_string()).ok()
    }

    #[test]
    fn only_an_address_on_this_machine_is_used() {
        for url in ["http://127.0.0.1:4711", "http://localhost:4711/"] {
            assert_eq!(read(url).map(|address| address.port), Some(4711), "{url}");
        }
        for url in [
            "http://10.0.0.1:4711",
            "http://127.0.0.1",
            "http://127.0.0.1.example.com:1",
            "",
        ] {
            assert_eq!(read(url), None, "{url}");
        }
    }

    #[test]
    fn an_error_has_no_part_of_the_input() {
        let error = Address::read(r#"{"rpcBaseUrl": "secret"#).expect_err("no JSON");
        assert!(!format!("{error:?}").contains("secret"));
    }
}
