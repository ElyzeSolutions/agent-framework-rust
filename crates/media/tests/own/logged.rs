//! No test of this program allows private data, so no line of the log has any. The level is always `trace`.

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use agent_framework_media::image::{ImageGenerator, ImageRequest, ImageResponse};
use agent_framework_media::speech::{
    SpeechToTextClient, SpeechToTextRequest, SpeechToTextResponse, SpeechToTextStream,
};
use agent_framework_media::{FileData, Layers, ServiceInfo};
use agent_framework_testkit::Logs;

#[derive(Default)]
struct Fake(ServiceInfo);

impl ImageGenerator for Fake {
    fn info(&self) -> &ServiceInfo {
        &self.0
    }

    fn generate(&self, _: ImageRequest) -> BoxFuture<'_, Result<ImageResponse>> {
        Box::pin(std::future::ready(Ok(ImageResponse::default())))
    }
}

impl SpeechToTextClient for Fake {
    fn info(&self) -> &ServiceInfo {
        &self.0
    }

    fn listen(&self, _: SpeechToTextRequest) -> SpeechToTextStream {
        SpeechToTextStream::from_response(SpeechToTextResponse::new("private words"))
    }
}

#[tokio::test]
async fn the_level_alone_shows_no_private_data() {
    let logs = Logs::start();
    let images = Layers::<dyn ImageGenerator>::new(Fake::default());
    let request = ImageRequest::new("private words");
    images.logged().build().generate(request).await.unwrap();
    let ears = Layers::<dyn SpeechToTextClient>::new(Fake::default());
    let request = SpeechToTextRequest::new(FileData::new(vec![1, 2]));
    let heard = ears.logged().build().listen(request).finish().await;
    assert_eq!(heard.unwrap().text(), "private words");

    let lines = logs.lines();
    assert_eq!(lines.len(), 4, "{lines:?}");
    let is_private = |(_, line): &(_, String)| line.contains("private");
    assert!(!lines.iter().any(is_private), "{lines:?}");
}
