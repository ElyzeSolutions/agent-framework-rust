use agent_framework_core::Delivery;
use agent_framework_core::types::Result;
use agent_framework_media::Layers;
use agent_framework_media::speech::{
    TextToSpeechClient, TextToSpeechOptions, TextToSpeechRequest, TextToSpeechResponse,
    TextToSpeechStream, TextToSpeechUpdate,
};
use futures_util::{StreamExt as _, TryStreamExt as _};

use crate::support::{fake, sound};

/// A layer that changes nothing passes the request, its updates and its answer.
async fn check(delivery: Delivery) -> Result<()> {
    let inner = fake(move |request: TextToSpeechRequest| {
        assert_eq!(request.options.model.as_deref(), Some("some-model"));
        assert_eq!(request.delivery, delivery);
        TextToSpeechStream::generate(|out| async move {
            for update in [
                TextToSpeechUpdate::new(vec![sound(1)]),
                TextToSpeechUpdate::new(vec![sound(2)]),
                TextToSpeechUpdate::new(vec![sound(3)]),
            ] {
                out.send(update).await;
            }
            TextToSpeechResponse::from_updates([
                TextToSpeechUpdate::new(vec![sound(1)]),
                TextToSpeechUpdate::new(vec![sound(2)]),
                TextToSpeechUpdate::new(vec![sound(3)]),
            ])
        })
    });
    let client = Layers::<dyn TextToSpeechClient>::new(inner)
        .wrap_fn(|request, next| next.speak(request))
        .build();
    let options = TextToSpeechOptions {
        model: Some("some-model".to_owned()),
        ..TextToSpeechOptions::default()
    };
    let request = TextToSpeechRequest::new("hello")
        .with_options(options)
        .with_delivery(delivery);
    let mut answer = client.speak(request);
    let updates: Vec<_> = answer.by_ref().try_collect().await?;
    assert_eq!(
        updates,
        [
            TextToSpeechUpdate::new(vec![sound(1)]),
            TextToSpeechUpdate::new(vec![sound(2)]),
            TextToSpeechUpdate::new(vec![sound(3)])
        ]
    );
    assert_eq!(
        answer.finish().await?,
        TextToSpeechResponse::from_updates([
            TextToSpeechUpdate::new(vec![sound(1)]),
            TextToSpeechUpdate::new(vec![sound(2)]),
            TextToSpeechUpdate::new(vec![sound(3)])
        ])?
    );
    Ok(())
}

#[tokio::test]
async fn get_audio_async_defaults_to_inner_client_async() {
    check(Delivery::Whole).await.unwrap();
}

#[tokio::test]
async fn get_streaming_audio_async_defaults_to_inner_client_async() {
    check(Delivery::Streamed).await.unwrap();
}
