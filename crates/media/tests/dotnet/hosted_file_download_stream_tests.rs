use agent_framework_media::FileData;
use agent_framework_media::files::FileDownload;
use bytes::Bytes;

fn file(bytes: &'static [u8], media_type: Option<&str>, name: Option<&str>) -> FileDownload {
    FileDownload::from_data(FileData {
        bytes: Bytes::from_static(bytes),
        media_type: media_type.map(str::to_owned),
        name: name.map(str::to_owned),
    })
}

#[tokio::test]
async fn to_data_content_async_buffers_stream_content() {
    let file = file(&[10, 20, 30], Some("application/json"), Some("data.json"));
    let content = file.to_content(100).await.unwrap();
    assert_eq!(content.bytes().unwrap().unwrap(), [10, 20, 30]);
    assert_eq!(content.media_type(), Some("application/json"));
    let name = content.as_media().unwrap().name.as_deref();
    assert_eq!(name, Some("data.json"));
}

#[tokio::test]
async fn to_data_content_async_null_media_type_defaults_to_octet_stream() {
    let content = file(&[1, 2], None, None).to_content(100).await.unwrap();
    assert_eq!(content.bytes().unwrap().unwrap(), [1, 2]);
    assert_eq!(content.media_type(), Some("application/octet-stream"));
    assert_eq!(content.as_media().unwrap().name, None);
}

#[tokio::test]
async fn to_data_content_async_empty_stream_returns_empty_data() {
    let content = file(&[], None, None).to_content(100).await.unwrap();
    assert_eq!(content.bytes().unwrap(), Some(Vec::new()));
}
