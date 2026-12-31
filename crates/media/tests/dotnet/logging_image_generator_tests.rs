use agent_framework_core::types::Content;
use agent_framework_media::Layers;
use agent_framework_media::image::{ImageGenerator, ImageOptions, ImageRequest, ImageResponse};
use agent_framework_testkit::Logs;

use crate::support::{fake, split};

async fn check(request: ImageRequest) {
    let logs = Logs::start();
    let inner = fake(|_: ImageRequest| Ok(ImageResponse::default()));
    let generator = Layers::<dyn ImageGenerator>::new(inner).logged().build();
    let prompt = request.prompt.clone();
    generator.generate(request).await.unwrap();

    let (with_content, without) = split(logs.lines());
    let [line] = &with_content[..] else {
        panic!("{with_content:?}");
    };
    assert!(
        line.contains(&prompt) && line.contains("dall-e-3"),
        "{line}"
    );
    assert_eq!(without.len(), 2);
    assert!(without[0].starts_with("The image request starts."));
    assert!(without[1].starts_with("The images are ready."));
    let secret = |line: &String| line.contains(&prompt) || line.contains("dall-e-3");
    assert!(!without.iter().any(secret), "{without:?}");
}

fn options() -> ImageOptions {
    ImageOptions {
        model: Some("dall-e-3".to_owned()),
        ..ImageOptions::default()
    }
}

#[tokio::test]
async fn generate_images_async_logs_invocation_and_completion() {
    check(ImageRequest::new("A beautiful sunset").with_options(options())).await;
}

#[tokio::test]
async fn generate_images_async_with_original_images_logs_invocation_and_completion() {
    let request = ImageRequest::new("Make it more colorful")
        .with_original(Content::data([1, 2, 3, 4], "image/png"))
        .with_options(options());
    check(request).await;
}
