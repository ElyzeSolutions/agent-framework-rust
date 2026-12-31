use agent_framework_core::embedding::EmbeddingOptions;
use agent_framework_core::types::{ErrorKind, UsageDetails};
use agent_framework_nvidia::{MOST_BYTES, MOST_INPUTS};

use crate::service::{Service, client_of, embed, embed_with, passage, texts};

#[tokio::test]
async fn test_requests_stay_within_the_batch_limit() {
    for (count, sizes) in [
        (MOST_INPUTS, vec![MOST_INPUTS]),
        (MOST_INPUTS + 1, vec![MOST_INPUTS, 1]),
    ] {
        let service = Service::counting(None);
        embed(&client_of(&service), texts(count)).await.unwrap();
        assert_eq!(service.sizes(), sizes);
    }
}

#[tokio::test]
async fn test_batched_results_keep_order_usage_and_options() {
    let service = Service::counting(None);
    let result = embed_with(&client_of(&service), texts(600), passage()).await;
    let result = result.unwrap();
    assert_eq!(service.sizes(), [256, 256, 88]);
    let first = result.iter().map(|it| it.vector.to_f32().unwrap()[0]);
    let expected: Vec<_> = (0..600_u16).map(f32::from).collect();
    assert_eq!(first.collect::<Vec<_>>(), expected);
    let usage = UsageDetails::new().with(UsageDetails::INPUT, 600);
    assert_eq!(result.usage, Some(usage.with(UsageDetails::TOTAL, 600)));
    let bodies = service.bodies();
    assert!(bodies.iter().all(|body| body["input_type"] == "passage"));
}

#[tokio::test]
async fn test_empty_input_sends_no_request() {
    let service = Service::counting(None);
    let result = embed(&client_of(&service), Vec::<String>::new()).await;
    assert!(result.unwrap().is_empty());
    assert!(service.requests().is_empty());
}

#[tokio::test]
async fn test_invalid_options_fail_before_any_batch_is_sent() {
    let service = Service::counting(None);
    let options = EmbeddingOptions::new().with("input_type", "document");
    let error = embed_with(&client_of(&service), texts(600), options).await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("input_type"));
    assert!(service.requests().is_empty());
}

#[tokio::test]
async fn test_a_failed_batch_fails_the_whole_call() {
    let service = Service::counting(Some(2));
    let error = embed(&client_of(&service), texts(600)).await.unwrap_err();
    assert!(error.message().contains("rejected"), "{error}");
    assert_eq!(service.sizes(), [256, 256]);
}

#[tokio::test]
async fn test_batches_respect_count_and_byte_limits() {
    let long = "a".repeat(600_000);
    for (values, sizes) in [
        (vec![long; 5], vec![3, 2]),
        (vec!["a".repeat(MOST_BYTES + 1), "b".into()], vec![1, 1]),
        (vec!["é".repeat(400_000), "b".into()], vec![1, 1]),
        (vec!["short".into(); MOST_INPUTS * 2], vec![MOST_INPUTS; 2]),
    ] {
        let service = Service::counting(None);
        embed(&client_of(&service), values.clone()).await.unwrap();
        assert_eq!(service.sizes(), sizes);
        // Without the texts in the message: they are too long for it.
        let is_same = service.batches().concat() == values;
        assert!(is_same);
    }
}

#[tokio::test]
async fn test_large_documents_are_split_by_request_size() {
    let service = Service::counting(None);
    let values = vec!["a".repeat(600_000); 5];
    let result = embed(&client_of(&service), values).await.unwrap();
    assert_eq!(service.sizes(), [3, 2]);
    assert_eq!(result.len(), 5);
}
