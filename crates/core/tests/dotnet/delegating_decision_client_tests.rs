use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::decision::{
    DecisionClient, DecisionClientInfo, DecisionOptions, DecisionRequest, DecisionResponse,
};
use agent_framework_core::types::{Error, ErrorKind, Result};
use futures_util::FutureExt as _;
use tokio::sync::oneshot;

use crate::decisions::{mixed_response, request};

struct Waiting(Mutex<Option<oneshot::Receiver<DecisionResponse>>>);

impl DecisionClient for Waiting {
    fn decide<'a>(
        &'a self,
        seen: &'a DecisionRequest,
        options: &'a DecisionOptions,
    ) -> BoxFuture<'a, Result<DecisionResponse>> {
        assert_eq!(*seen, request());
        assert_eq!(options.model.as_deref(), Some("model"));
        let answer = self.0.lock().unwrap().take().unwrap();
        let lost = |_| Error::new(ErrorKind::Integration, "lost");
        Box::pin(async move { answer.await.map_err(lost) })
    }

    fn info(&self) -> DecisionClientInfo {
        DecisionClientInfo::new("inner")
    }
}

/// A client behind a pointer is the layer that changes nothing.
#[tokio::test]
async fn get_decision_async_defaults_to_inner_client_async() {
    let (send, receive) = oneshot::channel();
    let inner = Waiting(Mutex::new(Some(receive)));
    let outer: Arc<dyn DecisionClient> = Arc::new(Box::new(inner));
    assert_eq!(outer.info(), DecisionClientInfo::new("inner"));

    let (request, options) = (request(), DecisionOptions::new().model("model"));
    let mut answer = outer.decide(&request, &options);
    assert!((&mut answer).now_or_never().is_none());
    send.send(mixed_response()).unwrap();
    assert_eq!(answer.await.unwrap(), mixed_response());
}
