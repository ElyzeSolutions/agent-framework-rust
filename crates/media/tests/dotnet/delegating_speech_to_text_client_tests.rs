use agent_framework_core::Delivery;
use agent_framework_core::types::Result;
use agent_framework_media::speech::{
    SpeechToTextClient, SpeechToTextOptions, SpeechToTextRequest, SpeechToTextResponse,
    SpeechToTextStream, SpeechToTextUpdate,
};
use agent_framework_media::{FileData, Layers};
use futures_util::{StreamExt as _, TryStreamExt as _};

use crate::support::fake;

/// A layer that changes nothing passes the request, its updates and its answer.
async fn check(delivery: Delivery) -> Result<()> {
    let inner = fake(move |request: SpeechToTextRequest| {
        assert_eq!(request.options.model.as_deref(), Some("some-model"));
        assert_eq!(request.delivery, delivery);
        SpeechToTextStream::generate(|out| async move {
            for update in [
                SpeechToTextUpdate::new("part 1"),
                SpeechToTextUpdate::new("part 2"),
                SpeechToTextUpdate::new("part 3"),
            ] {
                out.send(update).await;
            }
            SpeechToTextResponse::from_updates([
                SpeechToTextUpdate::new("part 1"),
                SpeechToTextUpdate::new("part 2"),
                SpeechToTextUpdate::new("part 3"),
            ])
        })
    });
    let client = Layers::<dyn SpeechToTextClient>::new(inner)
        .wrap_fn(|request, next| next.listen(request))
        .build();
    let options = SpeechToTextOptions {
        model: Some("some-model".to_owned()),
        ..SpeechToTextOptions::default()
    };
    let request = SpeechToTextRequest::new(FileData::new(vec![1, 2, 3, 4]))
        .with_options(options)
        .with_delivery(delivery);
    let mut answer = client.listen(request);
    let updates: Vec<_> = answer.by_ref().try_collect().await?;
    assert_eq!(
        updates,
        [
            SpeechToTextUpdate::new("part 1"),
            SpeechToTextUpdate::new("part 2"),
            SpeechToTextUpdate::new("part 3")
        ]
    );
    assert_eq!(
        answer.finish().await?,
        SpeechToTextResponse::from_updates([
            SpeechToTextUpdate::new("part 1"),
            SpeechToTextUpdate::new("part 2"),
            SpeechToTextUpdate::new("part 3")
        ])?
    );
    Ok(())
}

#[tokio::test]
async fn get_text_async_defaults_to_inner_client_async() {
    check(Delivery::Whole).await.unwrap();
}

#[tokio::test]
async fn get_streaming_text_async_defaults_to_inner_client_async() {
    check(Delivery::Streamed).await.unwrap();
}
