use agent_framework_core::types::Content;
use agent_framework_media::FileData;
use agent_framework_media::image::{ImageOptions, ImageRequest};

#[test]
fn edit_image_async_data_content_calls_generate_images_async() {
    let image = Content::data([1, 2, 3, 4], "image/png");
    let request = ImageRequest::new("Edit this image").with_original(image.clone());
    assert_eq!(request.originals, [image]);
    assert_eq!(request.prompt, "Edit this image");
}

#[test]
fn edit_image_async_byte_array_calls_generate_images_async() {
    let image = FileData::new(vec![1, 2, 3, 4]).with_name("test.jpg");
    let request = ImageRequest::new("Edit this image").with_original_file(image);

    let [image] = &request.originals[..] else {
        panic!("one image");
    };
    assert_eq!(image.bytes().unwrap().unwrap(), [1, 2, 3, 4]);
    assert_eq!(image.media_type(), Some("image/jpeg"));
    let media = image.as_media().unwrap();
    assert_eq!(media.name.as_deref(), Some("test.jpg"));
}

#[test]
fn edit_image_async_byte_array_infers_correct_media_type() {
    let names = [
        ("test.png", "image/png"),
        ("test.jpg", "image/jpeg"),
        ("test.jpeg", "image/jpeg"),
        ("test.webp", "image/webp"),
        ("test.gif", "image/gif"),
        ("test.bmp", "image/bmp"),
        ("test.tiff", "image/tiff"),
        ("test.tif", "image/tiff"),
        ("test.unknown", "image/png"),
        ("TEST.PNG", "image/png"),
    ];
    for (name, media_type) in names {
        let image = FileData::new(vec![1, 2, 3, 4]).with_name(name);
        let request = ImageRequest::new("Edit").with_original_file(image);
        assert_eq!(
            request.originals[0].media_type(),
            Some(media_type),
            "{name}"
        );
    }
}

#[test]
fn edit_image_async_all_methods_pass_default_options_and_cancellation() {
    let content = Content::data([1], "image/png");
    let requests = [
        ImageRequest::new("Edit").with_original(content),
        ImageRequest::new("Edit").with_original_file(FileData::new(vec![1])),
    ];
    for request in requests {
        assert_eq!(request.options, ImageOptions::default());
        assert!(!request.call.stop.is_stopped());
    }
}
