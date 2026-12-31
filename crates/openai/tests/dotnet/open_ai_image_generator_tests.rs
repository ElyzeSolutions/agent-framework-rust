//! `OpenAIImageGeneratorTests.cs`

use agent_framework_media::image::ImageGenerator as _;
use agent_framework_openai::client::Environment;
use agent_framework_openai::media::OpenAiImageGenerator;

#[test]
fn as_i_image_generator_open_ai_client_produces_expected_metadata() {
    let builder = OpenAiImageGenerator::builder().environment(Environment::empty());
    let builder = builder.base_url("http://localhost/some/endpoint");
    let client = builder.api_key("key").model("dall-e-3").build().unwrap();
    let info = client.info();
    assert_eq!(info.provider.as_deref(), Some("openai"));
    assert_eq!(info.url.as_deref(), Some("http://localhost/some/endpoint/"));
    assert_eq!(info.default_model.as_deref(), Some("dall-e-3"));
}
