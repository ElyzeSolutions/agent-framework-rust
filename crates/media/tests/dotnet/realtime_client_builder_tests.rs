use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use agent_framework_media::realtime::{RealtimeClient, RealtimeRequest, RealtimeSession};
use agent_framework_media::{Layers, ServiceInfo};

use crate::support::{FakeRealtime, FakeSession};

type Order = Arc<Mutex<Vec<&'static str>>>;

struct Named {
    next: Arc<dyn RealtimeClient>,
    name: &'static str,
    order: Order,
}

impl RealtimeClient for Named {
    fn info(&self) -> &ServiceInfo {
        self.next.info()
    }

    fn open(&self, request: RealtimeRequest) -> BoxFuture<'_, Result<Arc<dyn RealtimeSession>>> {
        self.order.lock().unwrap().push(self.name);
        self.next.open(request)
    }
}

#[test]
fn build_with_no_middleware_returns_inner_client() {
    let inner: Arc<dyn RealtimeClient> = Arc::new(FakeRealtime::new(FakeSession::default()));
    let built = Layers::around(Arc::clone(&inner)).build();
    assert!(Arc::ptr_eq(&inner, &built));
}

#[tokio::test]
async fn build_pipeline_order_first_added_is_outermost() {
    let order = Order::default();
    let named = |name| {
        let order = Arc::clone(&order);
        move |next| Arc::new(Named { next, name, order }) as Arc<dyn RealtimeClient>
    };
    let client = Layers::<dyn RealtimeClient>::new(FakeRealtime::new(FakeSession::default()))
        .layer(named("first"))
        .layer(named("second"))
        .build();
    client.open(RealtimeRequest::default()).await.unwrap();
    assert_eq!(*order.lock().unwrap(), ["first", "second"]);
}
