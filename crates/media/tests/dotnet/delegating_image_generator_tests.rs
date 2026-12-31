use agent_framework_core::types::Content;
use agent_framework_media::Layers;
use agent_framework_media::image::{ImageGenerator, ImageOptions, ImageRequest, ImageResponse};

use crate::support::fake;

#[tokio::test]
async fn generate_images_async_defaults_to_inner_generator_async() {
    let expected = ImageResponse {
        contents: vec![Content::data([1], "image/png")],
        ..ImageResponse::default()
    };
    let answer = expected.clone();
    let inner = fake(move |request: ImageRequest| {
        assert_eq!(request.prompt, "test prompt");
        assert_eq!(request.options.count, Some(2));
        Ok(answer.clone())
    });
    let generator = Layers::<dyn ImageGenerator>::new(inner)
        .wrap_fn(|request, next| next.generate(request))
        .build();

    let request = ImageRequest::new("test prompt").with_options(ImageOptions {
        count: Some(2),
        ..ImageOptions::default()
    });
    assert_eq!(generator.generate(request).await.unwrap(), expected);
}
