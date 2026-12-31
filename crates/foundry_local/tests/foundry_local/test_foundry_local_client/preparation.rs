//! When the client downloads and loads its model.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::ChatOptions;
use agent_framework_foundry_local::{Catalog, Device};
use agent_framework_testkit::{FakeTransport, HttpReply};

use crate::service::{
    BOTH, FakeModel, FakeService, MODEL, build, hello, lazy, of, refused, run, send,
};

/// A server that answers only when the model is loaded.
fn after_loading(service: &FakeService, is_streamed: bool) -> FakeTransport {
    let model = service.public.clone();
    FakeTransport::new().otherwise(HttpReply::decide(move |_| {
        assert_eq!(model.counts().1, 1);
        hello(is_streamed)
    }))
}

#[test]
fn test_foundry_local_client_passes_download_controls() {
    let service = FakeService::running();
    let cancel = Arc::new(AtomicBool::new(false));
    let builder = of(&service).download_progress(|_| {});
    build(builder.download_cancel(Arc::clone(&cancel))).unwrap();
    let settings = service.public.download_settings();
    assert!(settings.progress.is_some());
    assert!(Arc::ptr_eq(&settings.cancel.unwrap(), &cancel));
    assert_eq!(service.public.counts(), (1, 1));
}

#[test]
fn test_foundry_local_client_cancelled_download_does_not_load() {
    let service = FakeService::running();
    let cancel = Arc::new(AtomicBool::new(true));
    let text = refused(of(&service).download_cancel(cancel));
    assert!(text.contains("download cancelled"));
    assert!(service.public.download_settings().progress.is_none());
    assert_eq!(service.public.counts(), (1, 0));
    assert_eq!(service.did("stop"), 0);
}

#[test]
fn test_foundry_local_client_skips_download_controls_without_preparation() {
    let service = FakeService::running();
    let builder = of(&service).download_progress(|_| {});
    let builder = builder.download_cancel(Arc::default());
    build(builder.prepare_on_request()).unwrap();
    assert_eq!(service.public.counts(), (0, 0));
}

#[test]
fn test_foundry_local_client_init_with_prepare_model_false() {
    let service = FakeService::running();
    build(of(&service).prepare_on_request()).unwrap();
    assert_eq!(service.public.counts(), (0, 0));
}

#[test]
fn test_foundry_local_eager_preparation_still_prepares_during_construction() {
    for is_streamed in BOTH {
        let service = FakeService::running();
        let server = after_loading(&service, is_streamed);
        run(async {
            let client = of(&service).connect_with(|_| Ok(server)).build().await;
            let client = client.unwrap();
            assert_eq!(service.public.counts(), (1, 1));
            let answer = send(&client, ChatOptions::default(), is_streamed).await;
            assert_eq!(answer.unwrap().text(), "Hello");
            assert_eq!(service.public.counts(), (1, 1));
        });
    }
}

/// The native part of the real service runs on another thread. Here only the settings and the order count.
#[test]
fn test_foundry_local_lazy_preparation_pins_variant_and_preserves_download_controls() {
    for (is_streamed, catalog) in [
        (false, Catalog::Public),
        (true, Catalog::Public),
        (false, Catalog::Local),
        (true, Catalog::Local),
    ] {
        let service = FakeService::running();
        let gpu = FakeModel::new("selected-gpu:2", Some(Device::Gpu));
        let _ = service.of_catalog(catalog).clone().with_variant(&gpu);
        let progress = Arc::new(Mutex::new(Vec::new()));
        let (seen, cancel) = (Arc::clone(&progress), Arc::new(AtomicBool::new(false)));
        let server = FakeTransport::new().otherwise(hello(is_streamed));
        let own = server.clone();
        let builder = of(&service).model("model-alias").catalog(catalog);
        let builder = builder.device(Device::Gpu).prepare_on_request();
        let builder = builder.download_progress(move |percent| seen.lock().unwrap().push(percent));
        let builder = builder.download_cancel(Arc::clone(&cancel));
        run(async {
            let client = builder.connect_with(|_| Ok(own)).build().await.unwrap();
            assert_eq!(gpu.counts(), (0, 0));
            for _ in 0..2 {
                let answer = send(&client, ChatOptions::default(), is_streamed).await;
                assert_eq!(answer.unwrap().text(), "Hello");
            }
        });
        let models: Vec<_> = server
            .bodies()
            .iter()
            .map(|body| body["model"].clone())
            .collect();
        assert_eq!(models, ["selected-gpu:2", "selected-gpu:2"]);
        assert_eq!(gpu.counts(), (1, 1));
        let used = gpu.download_settings().cancel.unwrap();
        assert!(Arc::ptr_eq(&used, &cancel));
        assert_eq!(service.of_catalog(catalog).counts(), (0, 0));
        assert_eq!(*progress.lock().unwrap(), [100.0]);
    }
}

#[test]
fn test_foundry_local_lazy_preparation_reuses_loaded_model() {
    for is_streamed in BOTH {
        let service = FakeService::running();
        let server = FakeTransport::new().otherwise(hello(is_streamed));
        run(async {
            let client = lazy(&service, &server).await;
            // The program loaded the model itself after it made the client.
            service.public.set_loaded();
            let answer = send(&client, ChatOptions::default(), is_streamed).await;
            assert_eq!(answer.unwrap().text(), "Hello");
        });
        assert_eq!(service.public.counts(), (0, 0));
    }
}

#[test]
fn test_foundry_local_lazy_preparation_failure_does_not_send_inference_and_can_retry() {
    for (is_streamed, stage) in [
        (false, "download"),
        (true, "download"),
        (false, "load"),
        (true, "load"),
    ] {
        let service = FakeService::running();
        let server = FakeTransport::new().otherwise(hello(is_streamed));
        service.public.fail_at(Some(stage));
        run(async {
            let client = lazy(&service, &server).await;
            let answer = send(&client, ChatOptions::default(), is_streamed).await;
            let error = answer.unwrap_err();
            assert!(error.message().contains(&format!("{stage} failed")));
            assert_eq!(server.sent().len(), 0);
            let loads = usize::from(stage == "load");
            assert_eq!(service.public.counts(), (1, loads));
            service.public.fail_at(None);
            let answer = send(&client, ChatOptions::default(), is_streamed).await;
            assert_eq!(answer.unwrap().text(), "Hello");
        });
        assert_eq!(server.sent().len(), 1);
        assert_eq!(service.did("stop"), 0);
    }
}

#[test]
fn test_foundry_local_lazy_preparation_serializes_clients_without_blocking_event_loop() {
    for is_streamed in BOTH {
        let service = FakeService::running();
        let gate = service.public.hold();
        let server = after_loading(&service, is_streamed);
        run(async {
            let ask = |client| async move {
                let answer = send(&client, ChatOptions::default(), is_streamed).await;
                answer.unwrap().text()
            };
            let first = tokio::spawn(ask(lazy(&service, &server).await));
            let second = tokio::spawn(ask(lazy(&service, &server).await));
            gate.entered.notified().await;
            tokio::task::yield_now().await;
            assert!(!first.is_finished() && !second.is_finished());
            assert_eq!(server.sent().len(), 0);
            gate.open.notify_one();
            let answers = (first.await.unwrap(), second.await.unwrap());
            assert_eq!(answers, ("Hello".to_owned(), "Hello".to_owned()));
        });
        assert_eq!(service.public.counts(), (1, 1));
        assert_eq!(server.sent().len(), 2);
    }
}

#[test]
fn test_foundry_local_cancelling_lazy_request_preserves_native_preparation() {
    for is_streamed in BOTH {
        let service = FakeService::running();
        let gate = service.public.hold();
        let server = after_loading(&service, is_streamed);
        run(async {
            let client = lazy(&service, &server).await;
            let other = client.clone();
            let first = tokio::spawn(async move {
                let answer = send(&other, ChatOptions::default(), is_streamed).await;
                answer.map(|answer| answer.text())
            });
            gate.entered.notified().await;
            first.abort();
            assert!(first.await.unwrap_err().is_cancelled());
            assert_eq!(server.sent().len(), 0);
            gate.open.notify_one();
            let answer = send(&client, ChatOptions::default(), is_streamed).await;
            assert_eq!(answer.unwrap().text(), "Hello");
        });
        assert_eq!(server.sent().len(), 1);
        assert_eq!(service.public.counts(), (1, 1));
        assert_eq!(service.did("stop"), 0);
    }
}

#[test]
fn test_foundry_local_deferred_download_honors_cancellation_event() {
    for is_streamed in BOTH {
        let service = FakeService::running();
        let server = FakeTransport::new();
        let (own, cancel) = (server.clone(), Arc::new(AtomicBool::new(false)));
        let builder = of(&service).prepare_on_request();
        let builder = builder.download_cancel(Arc::clone(&cancel));
        run(async {
            let client = builder.connect_with(|_| Ok(own)).build().await.unwrap();
            assert_eq!(service.public.counts(), (0, 0));
            cancel.store(true, Ordering::SeqCst);
            let answer = send(&client, ChatOptions::default(), is_streamed).await;
            let error = answer.unwrap_err();
            assert!(error.message().contains("download cancelled"));
        });
        assert_eq!(service.public.counts(), (1, 0));
        assert_eq!(server.sent().len(), 0);
    }
}

#[test]
fn test_foundry_local_lazy_preparation_does_not_provision_request_overrides() {
    for is_streamed in BOTH {
        let service = FakeService::running();
        let server = FakeTransport::new().reply(hello(is_streamed));
        let options = ChatOptions {
            model: Some("caller-prepared:1".to_owned()),
            ..ChatOptions::default()
        };
        run(async {
            let client = lazy(&service, &server).await;
            assert_eq!(client.model(), MODEL);
            let answer = send(&client, options, is_streamed).await;
            assert_eq!(answer.unwrap().text(), "Hello");
        });
        assert_eq!(server.bodies()[0]["model"], "caller-prepared:1");
        assert_eq!(service.public.counts(), (0, 0));
    }
}
