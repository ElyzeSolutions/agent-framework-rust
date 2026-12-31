use agent_framework_core::types::Content;
use agent_framework_media::FileData;
use agent_framework_media::speech::{
    SpeechToTextClient as _, SpeechToTextRequest, SpeechToTextResponse, SpeechToTextStream,
    SpeechToTextUpdate,
};
use futures_util::{StreamExt as _, TryStreamExt as _};

use crate::support::fake;

fn request() -> SpeechToTextRequest {
    let audio = Content::data([1, 2, 3, 4], "audio/wav");
    SpeechToTextRequest::new(FileData::from_content(&audio).unwrap())
}

#[tokio::test]
async fn get_text_async_creates_text_message_async() {
    let client = fake(|request: SpeechToTextRequest| {
        assert_eq!(request.audio.bytes[..], [1, 2, 3, 4]);
        assert_eq!(request.audio.media_type.as_deref(), Some("audio/wav"));
        SpeechToTextStream::from_response(SpeechToTextResponse::new("hello"))
    });
    let response = client.listen(request()).finish().await.unwrap();
    assert_eq!(response.text(), "hello");
}

#[tokio::test]
async fn get_streaming_text_async_creates_streaming_updates_async() {
    let client = fake(|_: SpeechToTextRequest| {
        SpeechToTextStream::generate(|out| async move {
            let updates = ["hello ", "world ", "!"].map(SpeechToTextUpdate::new);
            for update in updates.clone() {
                out.send(update).await;
            }
            SpeechToTextResponse::from_updates(updates)
        })
    });
    let mut answer = client.listen(request());
    let updates: Vec<_> = answer.by_ref().try_collect().await.unwrap();
    let texts: Vec<_> = updates.iter().map(SpeechToTextUpdate::text).collect();
    assert_eq!(texts, ["hello ", "world ", "!"]);
    assert_eq!(answer.finish().await.unwrap().text(), "hello world !");
}
