use agent_framework_core::Delivery;
use agent_framework_media::Layers;
use agent_framework_media::speech::{
    TextToSpeechClient, TextToSpeechOptions, TextToSpeechRequest, TextToSpeechResponse,
    TextToSpeechStream, TextToSpeechUpdate,
};
use agent_framework_testkit::Logs;

use crate::support::{fake, sound, split};

/// The lines with content.
async fn lines(delivery: Delivery) -> Vec<String> {
    let logs = Logs::start();
    let inner = fake(|request: TextToSpeechRequest| {
        let response = TextToSpeechResponse::new(vec![sound(1), sound(2)]);
        if request.delivery == Delivery::Whole {
            return TextToSpeechStream::from_response(response);
        }
        TextToSpeechStream::generate(|out| async move {
            out.send(TextToSpeechUpdate::new(vec![sound(1)])).await;
            out.send(TextToSpeechUpdate::new(vec![sound(2)])).await;
            Ok(response)
        })
    });
    let client = Layers::<dyn TextToSpeechClient>::new(inner)
        .logged()
        .build();
    let options = TextToSpeechOptions {
        voice: Some("alloy".to_owned()),
        ..TextToSpeechOptions::default()
    };
    let request = TextToSpeechRequest::new("Hello, world!")
        .with_options(options)
        .with_delivery(delivery);
    client.speak(request).finish().await.unwrap();

    let (with_content, without) = split(logs.lines());
    let private = |line: &String| line.contains("alloy") || line.contains("world");
    assert!(!without.iter().any(private), "{without:?}");
    assert_eq!(without.len(), 2, "{without:?}");
    assert!(with_content[0].contains("alloy") && with_content[0].contains("Hello, world!"));
    with_content
}

#[tokio::test]
async fn get_audio_async_logs_response_invocation_and_completion() {
    assert_eq!(lines(Delivery::Whole).await.len(), 1);
}

#[tokio::test]
async fn get_streaming_audio_async_logs_update_received() {
    assert_eq!(lines(Delivery::Streamed).await.len(), 3);
}
