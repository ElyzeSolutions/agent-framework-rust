use std::sync::{Arc, Mutex};

use agent_framework_media::Layers;
use agent_framework_media::image::{ImageGenerator, ImageRequest, ImageResponse};

use crate::support::fake;

#[tokio::test]
async fn builds_pipeline_in_order_added() {
    let order = Arc::new(Mutex::new(Vec::new()));
    let mut layers =
        Layers::<dyn ImageGenerator>::new(fake(|_: ImageRequest| Ok(ImageResponse::default())));
    for name in ["First", "Second", "Third"] {
        let order = Arc::clone(&order);
        layers = layers.wrap_fn(move |request, next| {
            order.lock().unwrap().push(name);
            next.generate(request)
        });
    }
    let generator = layers.build();
    generator.generate(ImageRequest::new("test")).await.unwrap();
    assert_eq!(*order.lock().unwrap(), ["First", "Second", "Third"]);
}
