//! Python: `devui/tests/devui/test_cleanup_hooks.py`.

use std::future::Ready;
use std::path::Path;
use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_devui::entity::{EntityLoader, Look, Registry};
use agent_framework_devui::{Entity, EntityKind};
use agent_framework_testkit::{ActingAgent, Logs};

use crate::helpers::{WEATHER_AGENT, mock_agent, write};

/// What was closed, in its order.
#[derive(Clone, Default)]
struct Closed(Arc<Mutex<Vec<&'static str>>>);

impl Closed {
    fn close(&self, name: &'static str) {
        self.0.lock().unwrap().push(name);
    }

    fn names(&self) -> Vec<&'static str> {
        self.0.lock().unwrap().clone()
    }

    /// A hook that closes this thing.
    fn hook(&self, name: &'static str) -> impl Fn() -> Ready<Result<()>> + use<> {
        let closed = self.clone();
        move || {
            closed.close(name);
            std::future::ready(Ok(()))
        }
    }
}

fn agent() -> Entity {
    mock_agent("test", "Test", "Test response")
}

/// The end of a server with this entity.
async fn end(entity: Entity) {
    let registry = Registry::new();
    registry.add(entity).unwrap();
    registry.clean().await;
}

#[tokio::test]
async fn test_register_cleanup_single_hook() {
    let closed = Closed::default();
    let entity = agent().cleanup(closed.hook("credential"));
    assert_eq!(closed.names(), [""; 0]);
    end(entity).await;
    assert_eq!(closed.names(), ["credential"]);
}

#[tokio::test]
async fn test_register_cleanup_multiple_hooks() {
    let closed = Closed::default();
    let entity = agent().cleanup(closed.hook("first"));
    let entity = entity.cleanup(closed.hook("second"));
    end(entity.cleanup(closed.hook("third"))).await;
    assert_eq!(closed.names(), ["first", "second", "third"]);
}

/// A hook that comes later counts also when the entity changed after the first one.
#[tokio::test]
async fn test_register_cleanup_incremental() {
    let closed = Closed::default();
    let entity = agent().cleanup(closed.hook("first"));
    let entity = entity.name("Another name");
    end(entity.cleanup(closed.hook("second"))).await;
    assert_eq!(closed.names(), ["first", "second"]);
}

#[tokio::test]
async fn test_no_cleanup_hooks() {
    let logs = Logs::start();
    end(agent()).await;
    let lines = logs.texts();
    assert!(!lines.iter().any(|line| line.contains("cleanup")));
}

#[tokio::test]
async fn test_mixed_async_sync_hooks() {
    let closed = Closed::default();
    let slow = closed.clone();
    let entity = agent().cleanup(move || {
        let closed = slow.clone();
        async move {
            tokio::task::yield_now().await;
            closed.close("slow");
            Ok(())
        }
    });
    end(entity.cleanup(closed.hook("quick"))).await;
    assert_eq!(closed.names(), ["slow", "quick"]);
}

#[tokio::test]
async fn test_cleanup_hook_error_handling() {
    let logs = Logs::start();
    let closed = Closed::default();
    let entity = agent().cleanup(|| async {
        let text = "Intentional error for testing";
        Err(Error::new(ErrorKind::Integration, text))
    });
    end(entity.cleanup(closed.hook("credential"))).await;
    assert_eq!(closed.names(), ["credential"]);
    let lines = logs.texts().join("\n");
    assert!(lines.contains("a cleanup hook failed"), "{lines}");
    assert!(!lines.contains("Intentional"), "{lines}");
}

/// The loader of the program gives the hook together with the entity.
struct Loader(Closed);

impl EntityLoader for Loader {
    fn look(&self, _: &Path) -> Option<Look> {
        Some(Look {
            kind: EntityKind::Agent,
            variables: Vec::new(),
        })
    }

    fn load<'a>(&'a self, _: &'a Path) -> BoxFuture<'a, Result<Entity>> {
        let entity = Entity::agent(ActingAgent::saying("Test"));
        let entity = entity.cleanup(self.0.hook("file"));
        Box::pin(async { Ok(entity) })
    }
}

#[tokio::test]
async fn test_cleanup_with_file_based_discovery() {
    let folder = tempfile::tempdir().unwrap();
    write(folder.path(), "test_agent/agent.yaml", WEATHER_AGENT);
    let closed = Closed::default();
    let loader = Arc::new(Loader(closed.clone()));
    let registry = Registry::from_folder(folder.path(), loader).unwrap();
    registry.load("test_agent").await.unwrap();
    assert_eq!(closed.names(), [""; 0]);
    registry.clean().await;
    assert_eq!(closed.names(), ["file"]);
}

#[tokio::test]
async fn test_cleanup_execution_order() {
    let closed = Closed::default();
    let mut entity = agent();
    for name in ["1", "2", "3"] {
        entity = entity.cleanup(closed.hook(name));
    }
    end(entity).await;
    assert_eq!(closed.names(), ["1", "2", "3"]);
}

#[tokio::test]
async fn test_custom_cleanup_logic() {
    let closed = Closed::default();
    let inner = closed.clone();
    let entity = agent().cleanup(move || {
        let closed = inner.clone();
        async move {
            for name in ["credential", "session", "cache"] {
                closed.close(name);
            }
            Ok(())
        }
    });
    end(entity).await;
    assert_eq!(closed.names(), ["credential", "session", "cache"]);
}
