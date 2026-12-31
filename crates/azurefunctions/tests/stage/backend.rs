//! What the routes of the app see of the host.

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_durable::Backend;
use agent_framework_durable::backend::{EntitySignal, OrchestrationInfo, RunStart};
use agent_framework_durable::durabletask::EntityId;
use serde_json::Value;

use super::{Stage, events};

fn ready<T: Send + 'static>(value: Result<T>) -> BoxFuture<'static, Result<T>> {
    Box::pin(std::future::ready(value))
}

/// A run starts at once. Its steps wait for [`Stage::work`].
impl Backend for Stage {
    fn signal(&self, _: EntitySignal) -> BoxFuture<'_, Result<()>> {
        unreachable!("a workflow sends no signals")
    }

    fn entity<'a>(&'a self, _: &'a EntityId) -> BoxFuture<'a, Result<Option<String>>> {
        unreachable!("a client of a workflow reads no entity")
    }

    fn start(&self, start: RunStart) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            self.online()?;
            if self.knows(&start.id) {
                return Err(Error::new(ErrorKind::InvalidValue, "the id is in use"));
            }
            self.desk().log.started.push(start.clone());
            let input = start.input.unwrap_or_default().to_string();
            self.open(&start.id, &start.name, &start.version, None, input)
                .await;
            if self.is_quick() {
                self.work().await;
            }
            Ok(())
        })
    }

    fn run<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Option<OrchestrationInfo>>> {
        if let Err(error) = self.online() {
            return ready(Err(error));
        }
        let mut desk = self.desk();
        desk.log.looks += 1;
        if desk.is_blind {
            return ready(Ok(None));
        }
        let prepared = desk.prepared.get_mut(id).and_then(|states| {
            if states.len() > 1 {
                states.pop_front()
            } else {
                states.front().cloned()
            }
        });
        drop(desk);
        ready(Ok(prepared.or_else(|| self.state_of(id))))
    }

    fn raise<'a>(
        &'a self,
        id: &'a str,
        event: &'a str,
        input: Option<Value>,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            self.online()?;
            let input = input.unwrap_or_default();
            let raised = (id.to_owned(), event.to_owned(), input.clone());
            self.desk().log.raised.push(raised);
            if self.knows(id) {
                self.feed(id, vec![(-1, events::raised(event, &input))])
                    .await;
            }
            Ok(())
        })
    }

    fn terminate<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<()>> {
        self.desk().log.ended.push(id.to_owned());
        ready(Ok(()))
    }

    fn purge<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<bool>> {
        unreachable!("a client of a workflow removes nothing")
    }
}

impl Stage {
    fn is_quick(&self) -> bool {
        self.desk().is_quick
    }

    fn online(&self) -> Result<()> {
        if self.desk().is_offline {
            return Err(Error::new(ErrorKind::Integration, "no connection"));
        }
        Ok(())
    }
}
