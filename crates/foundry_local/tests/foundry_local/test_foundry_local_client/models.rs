//! Which model and which variant the client takes.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use agent_framework_core::ChatOptions;
use agent_framework_core::types::ErrorKind;
use agent_framework_foundry_local::{Catalog, Device};
use agent_framework_testkit::FakeTransport;

use crate::service::{BOTH, FakeModel, FakeService, MODEL, build, hello, of, refused, run, send};

#[test]
fn test_foundry_local_client_selects_local_catalog() {
    for name in ["local-model", "local-model:1"] {
        let service = FakeService::running();
        let client = build(of(&service).model(name).catalog(Catalog::Local)).unwrap();
        let log = service.log();
        assert!(log.iter().all(|line| line.starts_with("Local")));
        assert_eq!(log.last().unwrap(), "Local variant local-model:1");
        assert_eq!(service.local.counts(), (1, 1));
        assert_eq!(client.model(), "local-model:1");
        let url = "http://localhost:5272/catalogs/local/v1/";
        assert_eq!(client.service_url(), url);
    }
}

#[test]
fn test_foundry_local_client_local_catalog_does_not_fall_back_to_public() {
    let service = FakeService::running();
    *service.fails_at.lock().unwrap() = Some("lookup");
    let builder = of(&service).model("test-model-id:1");
    assert!(refused(builder.catalog(Catalog::Local)).contains("not found"));
    assert_eq!(service.log(), ["Local variant test-model-id:1"]);
}

#[test]
fn test_foundry_local_client_local_catalog_respects_manual_preparation() {
    let service = FakeService::running();
    let builder = of(&service).model("local-model:1").catalog(Catalog::Local);
    let client = build(builder.prepare_on_request().without_start()).unwrap();
    assert_eq!(service.local.counts(), (0, 0));
    assert_eq!(service.did("start"), 0);
    let url = "http://localhost:5272/catalogs/local/v1/";
    assert_eq!(client.service_url(), url);
}

#[test]
fn test_foundry_local_client_local_catalog_selects_exact_device_variant() {
    let service = FakeService::running();
    let builder = of(&service).model("local-model:1").catalog(Catalog::Local);
    assert!(refused(builder.device(Device::Gpu)).contains("not found"));
    assert_eq!(service.log(), ["Local variant local-model:1"]);
    assert_eq!(service.local.counts(), (0, 0));
}

#[test]
fn test_foundry_local_client_local_catalog_preserves_download_controls() {
    let service = FakeService::running();
    let progress = Arc::new(Mutex::new(Vec::new()));
    let (seen, cancel) = (Arc::clone(&progress), Arc::new(AtomicBool::new(false)));
    let builder = of(&service).model("local-model:1").catalog(Catalog::Local);
    let builder = builder.download_progress(move |percent| seen.lock().unwrap().push(percent));
    build(builder.download_cancel(Arc::clone(&cancel))).unwrap();
    let used = service.local.download_settings().cancel.unwrap();
    assert!(Arc::ptr_eq(&used, &cancel));
    assert_eq!(*progress.lock().unwrap(), [100.0]);
    assert_eq!(service.local.counts(), (1, 1));
}

#[test]
fn test_foundry_local_client_local_catalog_http_route() {
    for is_streamed in BOTH {
        for other in [None, Some("other-local:2")] {
            let server = FakeTransport::new().reply(hello(is_streamed));
            let own = server.clone();
            let builder = of(&FakeService::running()).model("local-model:1");
            let builder = builder.catalog(Catalog::Local).connect_with(|url| {
                assert_eq!(url, "http://localhost:5272/catalogs/local/v1/");
                Ok(own)
            });
            let options = ChatOptions {
                model: other.map(str::to_owned),
                ..ChatOptions::default()
            };
            let answer = run(async {
                let client = builder.build().await.unwrap();
                send(&client, options, is_streamed).await.unwrap()
            });
            assert_eq!(answer.text(), "Hello");
            assert_eq!(server.sent()[0].path, "chat/completions");
            assert_eq!(
                server.bodies()[0]["model"],
                other.unwrap_or("local-model:1")
            );
        }
    }
}

#[test]
fn test_foundry_local_client_init_model_not_found() {
    let service = FakeService::running();
    *service.fails_at.lock().unwrap() = Some("lookup");
    let error = build(of(&service).model("unknown-model")).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("not found in Foundry Local"));
}

#[test]
fn test_foundry_local_client_uses_resolved_variant_id() {
    let service = FakeService::of(FakeModel::new("resolved-model-id:1", None));
    let client = build(of(&service).model("model-alias")).unwrap();
    assert_eq!(client.model(), "resolved-model-id:1");
    let expected = [
        "Public model model-alias",
        "Public variant resolved-model-id:1",
    ];
    assert_eq!(service.log(), expected);
    assert_eq!(service.public.counts(), (1, 1));
}

#[test]
fn test_foundry_local_client_exact_id_does_not_resolve_alias() {
    let service = FakeService::of(FakeModel::new("exact-variant:1", None));
    let client = build(of(&service).model("exact-variant:1")).unwrap();
    assert_eq!(client.model(), "exact-variant:1");
    assert_eq!(service.log(), ["Public variant exact-variant:1"]);
}

#[test]
fn test_foundry_local_client_selects_device_variant() {
    let gpu = FakeModel::new("gpu-variant:1", Some(Device::Gpu));
    let cpu = FakeModel::new(MODEL, Some(Device::Cpu)).with_variant(&gpu);
    let service = FakeService::of(cpu.clone());
    let device = "GPU".parse().unwrap();
    let client = build(of(&service).model("model-alias").device(device)).unwrap();
    assert_eq!(client.model(), "gpu-variant:1");
    assert_eq!((gpu.counts(), cpu.counts()), ((1, 1), (0, 0)));
}

#[test]
fn test_foundry_local_client_exact_id_rejects_wrong_device() {
    let service = FakeService::running();
    let text = refused(of(&service).model("exact-variant:1").device(Device::Gpu));
    assert!(text.contains("'exact-variant:1:GPU' not found"));
    assert_eq!(service.public.counts(), (0, 0));
}

#[test]
fn test_foundry_local_client_missing_device_variant() {
    let service = FakeService::running();
    let text = refused(of(&service).model("model-alias").device(Device::Gpu));
    assert!(text.contains("'model-alias:GPU' not found"));
}

#[test]
fn test_foundry_local_client_unknown_runtime_does_not_match_device() {
    let service = FakeService::of(FakeModel::new(MODEL, None));
    let text = refused(of(&service).model("model-alias").device(Device::Cpu));
    assert!(text.contains("'model-alias:CPU' not found"));
}

#[test]
fn test_foundry_local_client_invalid_device() {
    let error = "invalid".parse::<Device>().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("'CPU', 'GPU' or 'NPU'"));
}
