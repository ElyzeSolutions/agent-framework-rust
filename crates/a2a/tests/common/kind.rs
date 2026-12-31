//! A kind of connection without a network.

use std::sync::{Arc, Mutex};

use agent_framework_a2a::protocol::*;
use agent_framework_a2a::transport::{Transport, TransportFactory};

use crate::remote::Remote;

/// A kind of connection that writes down who asks for it.
#[derive(Clone)]
pub struct Kind {
    name: &'static str,
    /// The first calls fail.
    failures: usize,
    asked: Arc<Mutex<Vec<(String, String)>>>,
}

impl Kind {
    /// A kind with this name.
    pub fn new(name: &'static str, failures: usize) -> Self {
        let asked = Arc::default();
        Self {
            name,
            failures,
            asked,
        }
    }

    /// The addresses and the kinds.
    pub fn asked(&self) -> Vec<(String, String)> {
        self.asked.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl TransportFactory for Kind {
    fn protocol(&self) -> &str {
        self.name
    }

    async fn create(
        &self,
        _: &AgentCard,
        interface: &AgentInterface,
    ) -> Result<Box<dyn Transport>, A2AError> {
        let mut asked = self.asked.lock().unwrap();
        asked.push((interface.url.clone(), interface.protocol_binding.clone()));
        if asked.len() <= self.failures {
            return Err(A2AError::internal("no compatible transports found"));
        }
        Ok(Box::new(Remote::default()))
    }
}
