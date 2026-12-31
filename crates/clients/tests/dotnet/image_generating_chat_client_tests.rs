//! `ImageGeneratingChatClientTests.cs`
//!
//! In .NET another client inside of this one runs the functions. Here the client makes the images itself, so the answer goes on after
//! the image.

use agent_framework_clients::ChatLayers as _;
use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, ContentKind, UsageDetails,
};
use agent_framework_core::{BoxFuture, ChatOptions, Delivery, Tool};
use agent_framework_media::ServiceInfo;
use agent_framework_media::image::{ImageGenerator, ImageRequest, ImageResponse};
use agent_framework_testkit::{FakeClient, answer, say, update};
use serde_json::{Value, json};

use crate::support::{Shared, WAYS, read, request};

#[derive(Default)]
struct TestImages(ServiceInfo);

impl ImageGenerator for TestImages {
    fn info(&self) -> &ServiceInfo {
        &self.0
    }

    fn generate(
        &self,
        _: ImageRequest,
    ) -> BoxFuture<'_, agent_framework_core::types::Result<ImageResponse>> {
        let contents = vec![Content::data([1, 2, 3, 4], "image/png")];
        let response = ImageResponse {
            contents,
            ..ImageResponse::default()
        };
        Box::pin(async { Ok(response) })
    }
}

fn image_tool() -> Tool {
    let Value::Object(json) = json!({"type": "image_generation"}) else {
        unreachable!();
    };
    Tool::service(json)
}

fn dummy() -> Tool {
    Tool::declaration("DummyFunction", "", json!({"type": "object"}))
}

fn options(tools: Vec<Tool>) -> ChatOptions {
    ChatOptions {
        tools,
        ..ChatOptions::default()
    }
}

fn client(model: &FakeClient) -> Shared {
    model.clone().layers().images(TestImages::default()).build()
}

/// The names of the tools that the model saw, and its answer.
async fn ask(tools: Vec<Tool>, delivery: Delivery) -> (Vec<String>, ChatResponse) {
    let model = FakeClient::new([say("test response")]);
    let stream = client(&model).respond(request("test", options(tools), delivery));
    let (_, response) = read(stream).await;
    let seen = &model.requests()[0].options.tools;
    let names = seen.iter().map(|tool| tool.name().to_owned());
    (names.collect(), response.unwrap())
}

const NAMES: [&str; 3] = ["GenerateImage", "EditImage", "GetImagesForEdit"];

#[tokio::test]
async fn get_response_async_without_image_generation_tool_passes_through() {
    let (names, response) = ask(vec![dummy()], Delivery::Whole).await;
    assert_eq!(names, ["DummyFunction"]);
    assert_eq!(response.text(), "test response");
}

#[tokio::test]
async fn get_response_async_with_image_generation_tool_replaces_tool() {
    let (names, response) = ask(vec![image_tool()], Delivery::Whole).await;
    assert_eq!(names, NAMES);
    assert_eq!(response.text(), "test response");
}

#[tokio::test]
async fn get_response_async_with_mixed_tools_replaces_only_image_generation_tool() {
    let (names, _) = ask(vec![dummy(), image_tool()], Delivery::Whole).await;
    assert_eq!(names[0], "DummyFunction");
    assert_eq!(names[1..], NAMES);
}

#[tokio::test]
async fn use_image_generation_with_provided_image_generator_works() {
    let (_, response) = ask(Vec::new(), Delivery::Whole).await;
    assert_eq!(response.text(), "test response");
}

#[tokio::test]
async fn get_streaming_response_async_with_image_generation_tool_replaces_tool() {
    let (names, _) = ask(vec![image_tool()], Delivery::Streamed).await;
    assert_eq!(names, NAMES);
}

#[tokio::test]
async fn get_response_async_with_empty_tools_does_not_modify() {
    let (names, _) = ask(Vec::new(), Delivery::Whole).await;
    assert_eq!(names, Vec::<String>::new());
}

const CALL: &str = "image-call-id";

fn call() -> Content {
    Content::function_call(CALL, "GenerateImage", r#"{"prompt": "a cat"}"#)
}

/// The first update and the first message of the answer, when the model says this.
async fn show(
    contents: Vec<Content>,
    delivery: Delivery,
) -> (Vec<ChatResponseUpdate>, Vec<Content>) {
    let model = match delivery {
        Delivery::Whole => FakeClient::new([answer(contents)]),
        Delivery::Streamed => FakeClient::new([vec![update(contents)]]),
    };
    let model = model.then(say("There it is"));
    let stream = client(&model).respond(request("test", options(vec![image_tool()]), delivery));
    let (updates, response) = read(stream).await;
    (updates, response.unwrap().messages.remove(0).contents)
}

fn assert_is_image_call(content: &Content) {
    let ContentKind::ImageGenerationCall(call) = &content.kind else {
        panic!("{content:?}");
    };
    assert_eq!(call.image_id.as_deref(), Some(CALL));
}

#[tokio::test]
async fn get_response_async_with_function_call_content_replaces_with_image_generation_tool_call_content()
 {
    let (_, contents) = show(vec![call()], Delivery::Whole).await;
    assert_is_image_call(&contents[0]);
}

#[tokio::test]
async fn get_streaming_response_async_with_function_call_content_replaces_with_image_generation_tool_call_content()
 {
    let (updates, _) = show(vec![call()], Delivery::Streamed).await;
    assert_eq!(updates[0].contents.len(), 1);
    assert_is_image_call(&updates[0].contents[0]);
}

/// The contents of the model around the image call, and the place of the call.
fn positions() -> [(Vec<Content>, usize); 3] {
    let result = || Content::function_result("other-call-id", "other-result");
    let usage = Content::usage(UsageDetails::new().with(UsageDetails::INPUT, 5));
    [
        (vec![call(), result()], 0),
        (vec![result(), call()], 1),
        (vec![result(), call(), usage], 1),
    ]
}

fn assert_keeps_order(shown: &[Content], given: &[Content], place: usize) {
    assert!(shown.len() >= given.len(), "{shown:?}");
    for (index, content) in given.iter().enumerate() {
        if index == place {
            assert_is_image_call(&shown[index]);
        } else {
            assert_eq!(&shown[index], content);
        }
    }
}

#[tokio::test]
async fn get_response_async_function_call_content_surrounding_content_preserved_in_order() {
    for (given, place) in positions() {
        let (_, contents) = show(given.clone(), Delivery::Whole).await;
        assert_keeps_order(&contents, &given, place);
    }
}

#[tokio::test]
async fn get_streaming_response_async_function_call_content_surrounding_content_preserved_in_order()
{
    for (given, place) in positions() {
        let (updates, _) = show(given.clone(), Delivery::Streamed).await;
        assert_eq!(updates[0].contents.len(), given.len());
        assert_keeps_order(&updates[0].contents, &given, place);
    }
}

#[tokio::test]
async fn get_response_async_with_null_options_does_not_throw() {
    for delivery in WAYS {
        let model = FakeClient::new([say("test response")]);
        let stream = client(&model).respond(request("test", ChatOptions::default(), delivery));
        assert_eq!(read(stream).await.1.unwrap().text(), "test response");
    }
}
