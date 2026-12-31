use std::sync::Arc;

use agent_framework_core::StopToken;
use agent_framework_core::types::Content;
use agent_framework_media::image::{
    ImageGenerator as _, ImageOptions, ImageRequest, ImageResponse,
};

use crate::support::{fake, seen};

#[tokio::test]
async fn generate_images_async_calls_callback() {
    let expected = ImageResponse {
        contents: vec![Content::data([1, 2, 3], "image/png")],
        ..ImageResponse::default()
    };
    let answer = expected.clone();
    let stop = StopToken::new();
    let watched = stop.clone();
    let generator = fake(move |request: ImageRequest| {
        assert_eq!(request.prompt, "Test prompt");
        assert!(!request.call.stop.is_stopped());
        watched.stop("test");
        assert!(request.call.stop.is_stopped());
        Ok(answer.clone())
    });

    let mut request = ImageRequest::new("Test prompt");
    request.call.stop = stop;
    assert_eq!(generator.generate(request).await.unwrap(), expected);
}

#[tokio::test]
async fn generate_images_async_with_options_passes_through_correctly() {
    let options = ImageOptions {
        count: Some(3),
        model: Some("test-model".to_owned()),
        media_type: Some("image/png".to_owned()),
        ..ImageOptions::default()
    };
    let requests = seen();
    let kept = Arc::clone(&requests);
    let generator = fake(move |request: ImageRequest| {
        kept.lock().unwrap().push(request);
        Ok(ImageResponse::default())
    });

    let request = ImageRequest::new("Test prompt").with_options(options.clone());
    generator.generate(request).await.unwrap();

    let request = requests.lock().unwrap().remove(0);
    assert_eq!(request.prompt, "Test prompt");
    assert_eq!(request.options, options);
}

#[tokio::test]
async fn generate_images_async_with_edit_request_passes_through_correctly() {
    let original = Content::data([1, 2, 3, 4], "image/png");
    let wanted = original.clone();
    let generator = fake(move |request: ImageRequest| {
        assert_eq!(request.prompt, "Edit this image");
        assert_eq!(request.originals, std::slice::from_ref(&wanted));
        Ok(ImageResponse::default())
    });

    let request = ImageRequest::new("Edit this image").with_original(original);
    generator.generate(request).await.unwrap();
}
