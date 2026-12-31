use agent_framework_core::Delivery;
use agent_framework_media::speech::{
    SpeechToTextClient, SpeechToTextOptions, SpeechToTextRequest, SpeechToTextResponse,
    SpeechToTextStream, SpeechToTextUpdate,
};
use agent_framework_media::{FileData, Layers};
use agent_framework_testkit::Logs;

use crate::support::{fake, split};

/// The lines with content, and the lines without it.
async fn lines(delivery: Delivery) -> (Vec<String>, Vec<String>) {
    let logs = Logs::start();
    let inner = fake(|request: SpeechToTextRequest| {
        if request.delivery == Delivery::Whole {
            return SpeechToTextStream::from_response(SpeechToTextResponse::new("blue whale"));
        }
        SpeechToTextStream::generate(|out| async move {
            out.send(SpeechToTextUpdate::new("blue ")).await;
            out.send(SpeechToTextUpdate::new("whale")).await;
            Ok(SpeechToTextResponse::new("blue whale"))
        })
    });
    let client = Layers::<dyn SpeechToTextClient>::new(inner)
        .logged()
        .build();
    let options = SpeechToTextOptions {
        speech_language: Some("pt".to_owned()),
        ..SpeechToTextOptions::default()
    };
    let request = SpeechToTextRequest::new(FileData::new(vec![1, 2, 3, 4]))
        .with_options(options)
        .with_delivery(delivery);
    client.listen(request).finish().await.unwrap();

    let (with_content, without) = split(logs.lines());
    let private = |line: &String| {
        ["\"pt\"", "blue", "whale"]
            .iter()
            .any(|it| line.contains(it))
    };
    assert!(!without.iter().any(private), "{without:?}");
    assert_eq!(without.len(), 2, "{without:?}");
    assert!(with_content[0].contains("speech_language: Some(\"pt\")"));
    assert!(with_content.last().unwrap().contains("blue whale"));
    (with_content, without)
}

#[tokio::test]
async fn get_text_async_logs_response_invocation_and_completion() {
    let (with_content, _) = lines(Delivery::Whole).await;
    assert_eq!(with_content.len(), 2);
}

#[tokio::test]
async fn get_streaming_text_async_logs_update_received() {
    let (with_content, _) = lines(Delivery::Streamed).await;
    assert_eq!(with_content.len(), 4);
    assert!(with_content[1].contains("blue "));
    assert!(with_content[2].contains("whale"));
}
