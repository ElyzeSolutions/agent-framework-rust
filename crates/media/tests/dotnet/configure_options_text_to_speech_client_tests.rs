use agent_framework_core::Delivery;
use agent_framework_media::Layers;
use agent_framework_media::speech::{
    TextToSpeechClient, TextToSpeechOptions, TextToSpeechRequest, TextToSpeechResponse,
    TextToSpeechStream, TextToSpeechUpdate,
};
use futures_util::{StreamExt as _, TryStreamExt as _};

use crate::support::{fake, sound};

#[tokio::test]
async fn configure_options_returned_instance_passed_to_next_client() {
    for model in [None, Some("test".to_owned())] {
        for delivery in [Delivery::Whole, Delivery::Streamed] {
            let inner = fake(move |request: TextToSpeechRequest| {
                assert_eq!(request.options.model.as_deref(), Some("configured"));
                assert_eq!(request.delivery, delivery);
                assert!(request.call.stop.is_stopped());
                TextToSpeechStream::generate(|out| async move {
                    for update in [
                        TextToSpeechUpdate::new(vec![sound(1)]),
                        TextToSpeechUpdate::new(vec![sound(2)]),
                        TextToSpeechUpdate::new(vec![sound(3)]),
                    ] {
                        out.send(update).await;
                    }
                    Ok(TextToSpeechResponse::default())
                })
            });
            let provided = model.clone();
            let client = Layers::<dyn TextToSpeechClient>::new(inner)
                .configure(move |options| {
                    assert_eq!(options.model, provided);
                    options.model = Some("configured".to_owned());
                })
                .build();

            let options = TextToSpeechOptions {
                model: model.clone(),
                ..TextToSpeechOptions::default()
            };
            let request = TextToSpeechRequest::new("hello")
                .with_options(options)
                .with_delivery(delivery);
            request.call.stop.stop("test");
            let mut answer = client.speak(request);
            let updates: Vec<_> = answer.by_ref().try_collect().await.unwrap();
            assert_eq!(
                updates,
                [
                    TextToSpeechUpdate::new(vec![sound(1)]),
                    TextToSpeechUpdate::new(vec![sound(2)]),
                    TextToSpeechUpdate::new(vec![sound(3)])
                ]
            );
            assert_eq!(
                answer.finish().await.unwrap(),
                TextToSpeechResponse::default()
            );
        }
    }
}
