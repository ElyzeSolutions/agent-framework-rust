use agent_framework_core::Delivery;
use agent_framework_media::speech::{
    SpeechToTextClient, SpeechToTextOptions, SpeechToTextRequest, SpeechToTextResponse,
    SpeechToTextStream, SpeechToTextUpdate,
};
use agent_framework_media::{FileData, Layers};
use futures_util::{StreamExt as _, TryStreamExt as _};

use crate::support::fake;

#[tokio::test]
async fn configure_options_returned_instance_passed_to_next_client() {
    for model in [None, Some("test".to_owned())] {
        for delivery in [Delivery::Whole, Delivery::Streamed] {
            let inner = fake(move |request: SpeechToTextRequest| {
                assert_eq!(request.options.model.as_deref(), Some("configured"));
                assert_eq!(request.delivery, delivery);
                assert!(request.call.stop.is_stopped());
                SpeechToTextStream::generate(|out| async move {
                    for update in [
                        SpeechToTextUpdate::new("part 1"),
                        SpeechToTextUpdate::new("part 2"),
                        SpeechToTextUpdate::new("part 3"),
                    ] {
                        out.send(update).await;
                    }
                    Ok(SpeechToTextResponse::default())
                })
            });
            let provided = model.clone();
            let client = Layers::<dyn SpeechToTextClient>::new(inner)
                .configure(move |options| {
                    assert_eq!(options.model, provided);
                    options.model = Some("configured".to_owned());
                })
                .build();

            let options = SpeechToTextOptions {
                model: model.clone(),
                ..SpeechToTextOptions::default()
            };
            let request = SpeechToTextRequest::new(FileData::new(vec![1, 2, 3, 4]))
                .with_options(options)
                .with_delivery(delivery);
            request.call.stop.stop("test");
            let mut answer = client.listen(request);
            let updates: Vec<_> = answer.by_ref().try_collect().await.unwrap();
            assert_eq!(
                updates,
                [
                    SpeechToTextUpdate::new("part 1"),
                    SpeechToTextUpdate::new("part 2"),
                    SpeechToTextUpdate::new("part 3")
                ]
            );
            assert_eq!(
                answer.finish().await.unwrap(),
                SpeechToTextResponse::default()
            );
        }
    }
}
