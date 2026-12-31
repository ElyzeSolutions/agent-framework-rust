//! The tool choice of a request with images.

use agent_framework_clients::ImageGeneratingClient;
use agent_framework_core::types::Message;
use agent_framework_core::{Tool, ToolChoice};
use agent_framework_testkit::{FakeClient, answer, say};
use serde_json::json;

use super::{ask, draw, draws, options, run};

/// What the program does not allow stays closed after the first image, and after the last one.
#[tokio::test]
async fn the_list_of_the_program_stays() {
    let image = "image_generation";
    let only = |choice: ToolChoice, names: &[&str]| choice.only(names.iter().copied()).unwrap();
    for (given, limit, later) in [
        (
            only(ToolChoice::REQUIRED, &[image, "weather"]),
            2,
            only(
                ToolChoice::AUTO,
                &["weather", "GenerateImage", "EditImage", "GetImagesForEdit"],
            ),
        ),
        (
            only(ToolChoice::REQUIRED, &[image, "weather"]),
            1,
            only(ToolChoice::AUTO, &["weather"]),
        ),
        (only(ToolChoice::AUTO, &[image]), 1, ToolChoice::NONE),
    ] {
        let model = FakeClient::new([answer(vec![draw("c1", "a")]), say("done")]);
        let client = ImageGeneratingClient::new(model.clone(), draws()).limit(limit);
        let mut options = options();
        let tools = ["weather", "delete"];
        let tools = tools.map(|name| Tool::declaration(name, "", json!({"type": "object"})));
        options.tools.extend(tools);
        options.tool_choice = Some(given);
        run(&client, ask(vec![Message::user("Draw")], options))
            .await
            .unwrap();
        assert_eq!(model.requests()[1].options.tool_choice, Some(later));
    }
}

/// This model calls a tool against the choice. The choice stays, and no list of tools goes with it.
#[tokio::test]
async fn a_choice_without_tools_stays() {
    let model = FakeClient::default().with_final(answer(vec![draw("c1", "a")]));
    let model = model.with_final(say("done"));
    let client = ImageGeneratingClient::new(model.clone(), draws()).limit(1);
    let mut options = options();
    options
        .tools
        .push(Tool::declaration("weather", "", json!({"type": "object"})));
    options.tool_choice = Some(ToolChoice::NONE);
    run(&client, ask(vec![Message::user("Draw")], options))
        .await
        .unwrap();
    let requests = model.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].options.tool_choice, Some(ToolChoice::NONE));
}
