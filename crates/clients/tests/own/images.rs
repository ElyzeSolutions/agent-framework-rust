//! Images as a tool of every model.

mod choice;

use std::sync::{Arc, Mutex};

use agent_framework_clients::{ChatLayers as _, ImageGeneratingClient, ImageView};
use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, ContentKind, Error, ErrorKind, FinishReason,
    Message, Result, Role, UsageDetails,
};
use agent_framework_core::{
    BoxFuture, ChatClient, ChatOptions, ChatRequest, Delivery, Tool, ToolChoice, ToolMode, Values,
};
use agent_framework_media::ServiceInfo;
use agent_framework_media::image::{ImageGenerator, ImageRequest, ImageResponse, ImageSize};
use agent_framework_testkit::{FakeClient, Logs, Reply, answer, in_time, kinds, say, update};
use futures_util::StreamExt as _;
use serde_json::{Value, json};

type Answers = dyn Fn(&ImageRequest) -> Result<ImageResponse> + Send + Sync;

/// Draws, and remembers each request.
#[derive(Clone)]
struct Painter {
    info: ServiceInfo,
    seen: Arc<Mutex<Vec<ImageRequest>>>,
    answers: Arc<Answers>,
}

fn painter(
    answers: impl Fn(&ImageRequest) -> Result<ImageResponse> + Send + Sync + 'static,
) -> Painter {
    Painter {
        info: ServiceInfo::default(),
        seen: Arc::default(),
        answers: Arc::new(answers),
    }
}

/// The bytes of the image are the prompt.
fn draws() -> Painter {
    painter(|request| {
        Ok(ImageResponse {
            contents: vec![Content::data(request.prompt.as_bytes(), "image/png")],
            usage_details: Some(UsageDetails::new().with(UsageDetails::TOTAL, 7)),
            ..ImageResponse::default()
        })
    })
}

impl Painter {
    fn seen(&self) -> Vec<ImageRequest> {
        self.seen.lock().unwrap().clone()
    }
}

impl ImageGenerator for Painter {
    fn info(&self) -> &ServiceInfo {
        &self.info
    }

    fn generate(&self, request: ImageRequest) -> BoxFuture<'_, Result<ImageResponse>> {
        let answer = (self.answers)(&request);
        self.seen.lock().unwrap().push(request);
        Box::pin(async { answer })
    }
}

fn tool(json: Value) -> Tool {
    let Value::Object(json) = json else {
        panic!("a tool is an object");
    };
    Tool::service(json)
}

fn options() -> ChatOptions {
    ChatOptions {
        tools: vec![tool(json!({"type": "image_generation"}))],
        ..ChatOptions::default()
    }
}

fn draw(call_id: &str, prompt: &str) -> Content {
    let arguments = json!({"prompt": prompt}).to_string();
    Content::function_call(call_id, "GenerateImage", arguments)
}

fn ask(messages: Vec<Message>, options: ChatOptions) -> ChatRequest {
    ChatRequest::new(messages, options).with_delivery(Delivery::Whole)
}

async fn run(client: &dyn ChatClient, request: ChatRequest) -> Result<ChatResponse> {
    in_time(client.respond(request).finish()).await
}

fn messages_of(request: &ChatRequest) -> Vec<Message> {
    request.messages.visible().cloned().collect()
}

fn counted(contents: Vec<Content>, count: i64) -> ChatResponse {
    ChatResponse {
        usage_details: Some(UsageDetails::new().with(UsageDetails::TOTAL, count)),
        ..answer(contents)
    }
}

#[tokio::test]
async fn the_model_goes_on_after_its_image() {
    let model = FakeClient::new([
        counted(vec![Content::text("I draw. "), draw("c1", "a cat")], 10),
        counted(vec![Content::text("There it is.")], 20),
    ]);
    let images = draws();
    let client = model.clone().layers().images(images.clone()).build();
    let request = ask(vec![Message::user("Draw a cat")], options());
    let response = run(&client, request).await.unwrap();
    let expected = [
        "text",
        "image_generation_tool_call",
        "image_generation_tool_result",
        "text",
    ];
    assert_eq!(kinds(&response.messages), expected);
    // The counts of the image stay apart, because an image has another price.
    let usage = response.usage_details.unwrap();
    assert_eq!(usage.get(UsageDetails::TOTAL), Some(30));
    let result = serde_json::to_value(&response.messages[0].contents[2]).unwrap();
    assert!(result.to_string().contains("usage_details"), "{result}");

    assert_eq!(images.seen()[0].prompt, "a cat");
    // The model reads a normal call with a result, and not the bytes of the image.
    let second = messages_of(&model.requests()[1]);
    assert_eq!(
        kinds(&second),
        ["text", "text", "function_call", "function_result"]
    );
    let result = serde_json::to_string(&second[2]).unwrap();
    assert!(
        result.contains("[image:") && !result.contains("base64"),
        "{result}"
    );
}

/// Parts of a call come without a name and without an id, and a reader must never see them.
#[tokio::test]
async fn a_reader_of_a_stream_sees_one_call_and_its_image() {
    let part =
        |id: &str, name: &str, text: &str| update(vec![Content::function_call(id, name, text)]);
    let end = ChatResponseUpdate {
        finish_reason: Some(FinishReason::TOOL_CALLS),
        ..update(Vec::new())
    };
    let first = vec![
        part("c1", "GenerateImage", "{\"prompt\""),
        part("", "", ": \"a "),
        part("c1", "", "cat\"}"),
        end,
    ];
    let model = FakeClient::new([Reply::from(first), Reply::from(say("There it is."))]);
    let images = draws();
    let client = model.layers().images(images.clone()).build();
    let request = ChatRequest::new(vec![Message::user("Draw a cat")], options());
    let mut stream = client.respond(request);
    let mut updates = Vec::new();
    while let Some(update) = in_time(stream.next()).await {
        updates.push(update.unwrap());
    }
    let contents = updates.iter().flat_map(|update| &update.contents);
    let kinds: Vec<_> = contents.map(Content::type_name).collect();
    let expected = [
        "image_generation_tool_call",
        "image_generation_tool_result",
        "text",
    ];
    assert_eq!(kinds, expected);
    // `tool_calls` would tell the reader that the program has something to do.
    let reasons: Vec<_> = updates
        .iter()
        .filter_map(|it| it.finish_reason.clone())
        .collect();
    assert!(!reasons.contains(&FinishReason::TOOL_CALLS), "{reasons:?}");
    assert_eq!(images.seen()[0].prompt, "a cat");
    let joined = ChatResponse::from_updates(updates).unwrap();
    assert_eq!(joined.text(), "There it is.");
}

/// The run has to call the other tool. The next request has the image already.
#[tokio::test]
async fn a_call_of_another_tool_goes_to_the_run() {
    let other = Content::function_call("c2", "weather", "{}");
    for delivery in [Delivery::Whole, Delivery::Streamed] {
        let mut first = answer(vec![draw("c1", "a cat"), other.clone()]);
        first.finish_reason = Some(FinishReason::TOOL_CALLS);
        let model = FakeClient::new([first]);
        let client = model.clone().layers().images(draws()).build();
        let request = ask(vec![Message::user("Draw")], options()).with_delivery(delivery);
        let response = run(&client, request).await.unwrap();
        assert_eq!(model.calls(), 1);
        assert_eq!(response.finish_reason, Some(FinishReason::TOOL_CALLS));
        let expected = [
            "image_generation_tool_call",
            "function_call",
            "image_generation_tool_result",
        ];
        assert_eq!(kinds(&response.messages), expected);
    }
}

/// The id of an image is the same in each request, and the model can use it to change the image.
#[tokio::test]
async fn an_image_can_change_in_a_later_request() {
    let id_of = |request: &ChatRequest| {
        let messages = messages_of(request);
        let texts = messages.iter().flat_map(|message| &message.contents);
        let text = texts
            .filter_map(Content::as_text)
            .find(|text| text.starts_with("[image:"));
        text.unwrap().to_owned()
    };
    let model = FakeClient::new([say("nothing yet")]);
    let edit = Reply::decide(move |request: &ChatRequest| {
        let arguments = json!({"prompt": "a red cat", "imageId": id_of(request)});
        answer(vec![Content::function_call(
            "c1",
            "EditImage",
            arguments.to_string(),
        )])
    });
    let model = model.then(edit).then(say("Now it is red."));
    let images = draws();
    let client = model.clone().layers().images(images.clone()).build();
    let cat = Content::data(b"cat", "image/png");
    let made = Content::image_generation_result("c0", vec![cat.clone()]);
    let history = vec![
        Message::user("Draw a cat"),
        Message::new(
            Role::ASSISTANT,
            vec![Content::image_generation_call("c0"), made],
        ),
        Message::user("Make it red"),
    ];
    run(&client, ask(history.clone(), options())).await.unwrap();
    run(&client, ask(history, options())).await.unwrap();
    let requests = model.requests();
    assert_eq!(id_of(&requests[0]), id_of(&requests[1]));
    let history = serde_json::to_string(&messages_of(&requests[0])).unwrap();
    assert!(!history.contains("base64"), "{history}");
    let seen = images.seen();
    assert_eq!(seen[0].prompt, "a red cat");
    assert_eq!(seen[0].originals, [cat]);
}

#[tokio::test]
async fn the_program_chooses_the_images_that_the_model_sees() {
    let photo = Content::data(b"photo", "image/jpeg");
    let made = Content::image_generation_result("c0", vec![Content::data(b"cat", "image/png")]);
    let history = [
        Message::new(Role::USER, vec![photo]),
        Message::new(Role::ASSISTANT, vec![made]),
    ];
    let views = [
        (ImageView::FromPerson, vec!["data", "text", "text"]),
        (ImageView::All, vec!["data", "text", "data", "text"]),
        (ImageView::Nothing, vec!["text", "text"]),
    ];
    for (view, expected) in views {
        let model = FakeClient::new([say("ok")]);
        let client = ImageGeneratingClient::new(model.clone(), draws()).view(view);
        run(&client, ask(history.to_vec(), options()))
            .await
            .unwrap();
        assert_eq!(
            kinds(&messages_of(&model.requests()[0])),
            expected,
            "{view:?}"
        );
    }
    // Without the tool, the photo has no name. The made image still has another form than the service knows.
    let model = FakeClient::new([say("ok")]);
    let client = ImageGeneratingClient::new(model.clone(), draws());
    run(&client, ask(history.to_vec(), ChatOptions::default()))
        .await
        .unwrap();
    assert_eq!(kinds(&messages_of(&model.requests()[0])), ["data", "text"]);
}

/// The model never stops to ask. The limit ends that, and the other tools stay possible.
#[tokio::test]
async fn a_model_cannot_draw_for_ever() {
    let model = FakeClient::default();
    let greedy = |request: &ChatRequest| {
        let calls = answer(vec![draw("c1", "a"), draw("c2", "b")]);
        let choice = request.options.tool_choice.as_ref();
        if choice.is_some_and(|choice| choice.allowed().is_some()) {
            say("done")
        } else {
            calls
        }
    };
    let model = (0..5).fold(model, |model, _| model.then(Reply::decide(greedy)));
    let images = draws();
    let client = ImageGeneratingClient::new(model.clone(), images.clone()).limit(3);
    let mut options = options();
    options
        .tools
        .push(Tool::declaration("weather", "", json!({"type": "object"})));
    options.tools.push(tool(json!({"type": "web_search"})));
    let response = run(&client, ask(vec![Message::user("Draw")], options))
        .await
        .unwrap();
    assert_eq!(images.seen().len(), 3);
    assert_eq!(model.calls(), 3);
    assert_eq!(response.text(), "done");
    let last = &model.requests()[2];
    let choice = last.options.tool_choice.as_ref().unwrap();
    let others = ["weather", "web_search"].map(str::to_owned);
    assert_eq!(choice.allowed(), Some(&others[..]));
    let refused = serde_json::to_string(&messages_of(last)).unwrap();
    assert!(refused.contains("no more images"), "{refused}");
}

/// A model that does not follow the tool choice must not hold the request.
#[tokio::test]
async fn a_model_that_ignores_the_limit_ends_the_request() {
    let calls = || Reply::decide(|_| answer(vec![draw("c1", "a cat")]));
    let model = (0..9).fold(FakeClient::default(), |model, _| model.then(calls()));
    let images = draws();
    let client = ImageGeneratingClient::new(model.clone(), images.clone()).limit(1);
    run(&client, ask(vec![Message::user("Draw")], options()))
        .await
        .unwrap();
    assert_eq!((model.calls(), images.seen().len()), (2, 1));
}

/// The service refuses a request that has only a part of the results. So the model makes one call at a time there.
#[tokio::test]
async fn a_service_with_the_history_never_waits_for_a_result() {
    let weather = || Tool::declaration("weather", "", json!({"type": "object"}));
    for (store, has_other, expected) in [
        (Some(true), true, Some(false)),
        (Some(true), false, None),
        (None, true, None),
    ] {
        let model = FakeClient::new([say("done")]);
        let client = model.clone().layers().images(draws()).build();
        let mut options = options();
        options.store = store;
        options.tools.extend(has_other.then(weather));
        run(&client, ask(vec![Message::user("Draw")], options))
            .await
            .unwrap();
        let seen = &model.requests()[0].options;
        assert_eq!(seen.allow_multiple_tool_calls, expected);
    }
}

/// The first answer had the call that the program asked for.
#[tokio::test]
async fn a_required_tool_is_required_once() {
    let model = FakeClient::new([answer(vec![draw("c1", "a cat")]), say("done")]);
    let client = model.clone().layers().images(draws()).build();
    let options = ChatOptions {
        tool_choice: Some(ToolChoice::REQUIRED),
        ..options()
    };
    run(&client, ask(vec![Message::user("Draw")], options))
        .await
        .unwrap();
    let modes = model.requests();
    let modes = modes
        .iter()
        .map(|it| it.options.tool_choice.as_ref().map(ToolChoice::mode));
    assert_eq!(modes.collect::<Vec<_>>(), [Some(ToolMode::Required), None]);
}

#[tokio::test]
async fn a_failed_image_is_no_error_and_its_reason_stays_secret() {
    let logs = Logs::start();
    let images = painter(|_| Err(Error::new(ErrorKind::Integration, "refused: secret prompt")));
    let model = FakeClient::new([answer(vec![draw("c1", "a cat")]), say("Sorry.")]);
    let client = model.clone().layers().images(images).build();
    let response = run(&client, ask(vec![Message::user("Draw")], options()))
        .await
        .unwrap();
    assert_eq!(response.text(), "Sorry.");
    let shown = serde_json::to_string(&response).unwrap();
    assert!(shown.contains("could not be made"), "{shown}");
    let read = serde_json::to_string(&messages_of(&model.requests()[1])).unwrap();
    let logs = format!("{:?}", logs.lines());
    for text in [shown, read, logs.clone()] {
        assert!(!text.contains("secret"), "{text}");
    }
    assert!(logs.contains("Integration"), "{logs}");
}

#[tokio::test]
async fn a_broken_call_gets_an_explanation() {
    let calls = vec![
        Content::function_call("c1", "GenerateImage", "{\"prompt\":"),
        Content::function_call(
            "c2",
            "EditImage",
            r#"{"prompt": "red", "imageId": "nobody"}"#,
        ),
        Content::function_call("c3", "GetImagesForEdit", "{}"),
    ];
    let model = FakeClient::new([answer(calls), say("done")]);
    let images = draws();
    let client = model.clone().layers().images(images.clone()).build();
    let response = run(&client, ask(vec![Message::user("Draw")], options()))
        .await
        .unwrap();
    assert!(images.seen().is_empty());
    let results = messages_of(&model.requests()[1]);
    let results = &results.last().unwrap().contents;
    let text = |index: usize| serde_json::to_string(&results[index]).unwrap();
    assert!(text(0).contains("needs a prompt"), "{}", text(0));
    assert!(text(1).contains("no image with this id"), "{}", text(1));
    assert!(text(2).contains("[]"), "{}", text(2));
    // The reader does not see a call that only looks.
    let calls = response
        .messages
        .iter()
        .flat_map(|message| &message.contents);
    let calls = calls.filter(|it| matches!(it.kind, ContentKind::ImageGenerationCall(_)));
    assert_eq!(calls.count(), 2);
}

#[derive(Debug, Clone, PartialEq)]
struct Team(&'static str);

#[tokio::test]
async fn the_options_of_the_tool_go_to_the_image_service_and_the_values_of_the_run_do_not() {
    let json = json!({
        "type": "image_generation", "size": "1024x1536", "output_format": "webp", "model": "painter",
        "quality": "high", "partial_images": 2,
    });
    let model = FakeClient::new([answer(vec![draw("c1", "a cat")]), say("done")]);
    let images = draws();
    let client = ImageGeneratingClient::new(model, images.clone());
    let client = client.change_request(|request, call| {
        let team = call.values.get::<Team>().unwrap().0;
        request.options.extra.insert("user".into(), team.into());
    });
    let options = ChatOptions {
        tools: vec![tool(json)],
        ..ChatOptions::default()
    };
    let mut request = ask(vec![Message::user("Draw")], options);
    request.call.values = Values::new().with(Team("support"));
    run(&client, request).await.unwrap();
    let seen = &images.seen()[0];
    assert_eq!(seen.call.values.get::<Team>(), None);
    let options = &seen.options;
    assert_eq!(options.model.as_deref(), Some("painter"));
    assert_eq!(options.size, Some(ImageSize::new(1024, 1536)));
    assert_eq!(options.media_type.as_deref(), Some("image/webp"));
    assert_eq!(options.count, Some(1));
    assert_eq!(
        json!(options.extra),
        json!({"quality": "high", "user": "support"})
    );
}

/// The service has the history. Only the new messages go there.
#[tokio::test]
async fn a_conversation_of_the_service_goes_on() {
    let mut first = answer(vec![draw("c1", "a cat")]);
    first.conversation_id = Some("conv_1".into());
    let model = FakeClient::new([first, say("done")]);
    let client = model.clone().layers().images(draws()).build();
    run(&client, ask(vec![Message::user("Draw")], options()))
        .await
        .unwrap();
    let second = &model.requests()[1];
    assert_eq!(second.options.conversation_id.as_deref(), Some("conv_1"));
    assert_eq!(kinds(&messages_of(second)), ["function_result"]);
}

#[tokio::test]
async fn an_own_tool_with_the_same_name_is_an_error() {
    let model = FakeClient::default();
    let client = model.clone().layers().images(draws()).build();
    let mut options = options();
    options.tools.push(Tool::declaration(
        "EditImage",
        "",
        json!({"type": "object"}),
    ));
    let error = run(&client, ask(vec![Message::user("Draw")], options))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(model.calls(), 0);
}
