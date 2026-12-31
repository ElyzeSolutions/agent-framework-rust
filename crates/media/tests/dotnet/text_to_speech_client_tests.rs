use agent_framework_media::speech::{
    TextToSpeechClient as _, TextToSpeechRequest, TextToSpeechResponse, TextToSpeechStream,
    TextToSpeechUpdate,
};
use futures_util::{StreamExt as _, TryStreamExt as _};

use crate::support::{fake, sound};

#[tokio::test]
async fn get_audio_async_creates_audio_response_async() {
    let client = fake(|request: TextToSpeechRequest| {
        assert_eq!(request.text, "Hello, world!");
        TextToSpeechStream::from_response(TextToSpeechResponse::new(vec![sound(1)]))
    });
    let request = TextToSpeechRequest::new("Hello, world!");
    let response = client.speak(request).finish().await.unwrap();
    assert_eq!(response.contents, [sound(1)]);
    assert_eq!(response.bytes().unwrap(), [1]);
}

#[tokio::test]
async fn get_streaming_audio_async_creates_streaming_updates_async() {
    let client = fake(|_: TextToSpeechRequest| {
        TextToSpeechStream::generate(|out| async move {
            let updates = [1, 2].map(|part| TextToSpeechUpdate::new(vec![sound(part)]));
            for update in updates.clone() {
                out.send(update).await;
            }
            TextToSpeechResponse::from_updates(updates)
        })
    });
    let mut answer = client.speak(TextToSpeechRequest::new("Hello, world!"));
    let updates: Vec<_> = answer.by_ref().try_collect().await.unwrap();
    assert_eq!(updates.len(), 2);
    assert_eq!(answer.finish().await.unwrap().bytes().unwrap(), [1, 2]);
}
