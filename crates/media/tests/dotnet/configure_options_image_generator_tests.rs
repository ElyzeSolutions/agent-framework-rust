use agent_framework_media::Layers;
use agent_framework_media::image::{ImageGenerator, ImageOptions, ImageRequest, ImageResponse};

use crate::support::fake;

#[tokio::test]
async fn configure_options_returned_instance_passed_to_next_generator() {
    for model in [None, Some("test".to_owned())] {
        let inner = fake(|request: ImageRequest| {
            assert_eq!(request.options.model.as_deref(), Some("configured"));
            assert!(request.call.stop.is_stopped());
            Ok(ImageResponse::default())
        });
        let provided = model.clone();
        let generator = Layers::<dyn ImageGenerator>::new(inner)
            .configure(move |options| {
                assert_eq!(options.model, provided);
                options.model = Some("configured".to_owned());
            })
            .build();

        let mut request = ImageRequest::new("test").with_options(ImageOptions {
            model: model.clone(),
            ..ImageOptions::default()
        });
        request.call.stop.stop("test");
        generator.generate(request.clone()).await.unwrap();
        assert_eq!(request.options.model, model);
        request.options.model = None;
    }
}
