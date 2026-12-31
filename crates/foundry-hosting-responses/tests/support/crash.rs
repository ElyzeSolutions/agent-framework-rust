//! A process that ends in the middle of its work.

use std::future::pending;
use std::pin::Pin;

use agent_framework_foundry_hosting::{FoundryServer, HostConfig, Protocol};

use super::Caller;
use super::sessions::until;

/// Does this work in a runtime of its own, and throws the runtime away as soon as `is_time` says so. Nothing that still ran there can
/// end in order. The clock of the runtime jumps over each pause.
pub(crate) async fn crash<F: Future<Output = ()>>(
    work: impl FnOnce() -> F + Send + 'static,
    is_time: impl Fn() -> bool + Send + 'static,
) {
    let process = move || {
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        let runtime = runtime.enable_all().start_paused(true).build().unwrap();
        runtime.block_on(async {
            let work = async {
                work().await;
                pending::<()>().await;
            };
            tokio::select! {
                () = work => {}
                () = until(is_time) => {}
            }
        });
    };
    tokio::task::spawn_blocking(process).await.unwrap();
}

/// A caller and the end of its server.
pub(crate) struct Life {
    pub(crate) caller: Caller,
    end: Pin<Box<dyn Future<Output = ()> + Send>>,
}

impl Life {
    pub(crate) fn new(host: impl Protocol, config: HostConfig) -> Self {
        let (router, end) = FoundryServer::from(config).with(host).unwrap().into_parts();
        Self {
            caller: Caller::of_router(router),
            end: Box::pin(end),
        }
    }

    /// The service stops the container.
    pub(crate) async fn end(self) {
        agent_framework_testkit::in_time(self.end).await;
    }
}
