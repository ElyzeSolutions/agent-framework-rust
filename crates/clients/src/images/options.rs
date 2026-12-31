//! Finds the image tool of a request and reads its options.

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{ChatOptions, Tool, ToolRunner};
use agent_framework_media::image::{ImageOptions, ImageSize};
use serde_json::Value;

use super::tools;

/// The type of the image tool.
const KIND: &str = "image_generation";

/// Puts functions in the place of the image tool. `None` when the request has no image tool. With several image tools the options of the
/// last one count.
pub(super) fn take_options(options: &mut ChatOptions) -> Result<Option<ImageOptions>> {
    let Some(place) = options
        .tools
        .iter()
        .position(|tool| json_of(tool).is_some())
    else {
        return Ok(None);
    };
    if let Some(tool) = options
        .tools
        .iter()
        .find(|tool| tools::is_ours(tool.name()))
    {
        let text = format!(
            "The tool '{}' has the name of a function for images. Give it another name.",
            tool.name()
        );
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    let mut found = ImageOptions::default();
    let mut all = Vec::with_capacity(options.tools.len() + 2);
    for (index, tool) in options.tools.iter().enumerate() {
        if index == place {
            all.extend(tools::functions());
        }
        match json_of(tool) {
            Some(json) => found = read(json),
            None => all.push(tool.clone()),
        }
    }
    options.tools = all;
    allow_functions(options)?;
    Ok(Some(found))
}

/// A list of allowed tools names the image tool by its type. The model only knows the functions in its place.
fn allow_functions(options: &mut ChatOptions) -> Result<()> {
    let Some(choice) = &options.tool_choice else {
        return Ok(());
    };
    let names = choice.allowed().unwrap_or_default();
    if !names.iter().any(|name| name == KIND) {
        return Ok(());
    }
    let others = names.iter().filter(|name| *name != KIND).cloned();
    let functions = tools::functions().into_iter();
    let functions = functions.map(|tool| tool.name().to_owned());
    options.tool_choice = Some(choice.clone().only(others.chain(functions))?);
    Ok(())
}

fn json_of(tool: &Tool) -> Option<&JsonMap> {
    let ToolRunner::Service(json) = tool.runner() else {
        return None;
    };
    let kind = json.get("type").and_then(Value::as_str);
    (kind == Some(KIND)).then_some(json)
}

fn read(json: &JsonMap) -> ImageOptions {
    let mut extra = json.clone();
    extra.remove("type");
    // The images arrive as a whole.
    extra.remove("partial_images");
    let mut text = |name: &str| match extra.remove(name) {
        Some(Value::String(text)) if !text.is_empty() => Some(text),
        _ => None,
    };
    let model = text("model");
    let format = text("output_format");
    let size = text("size");
    let pixels = size.as_deref().and_then(pixels);
    if let Some(size) = size.filter(|_| pixels.is_none()) {
        extra.insert("size".to_owned(), size.into());
    }
    ImageOptions {
        model,
        // The model asks for one image with each call.
        count: Some(1),
        size: pixels,
        media_type: format.map(|format| format!("image/{format}")),
        extra,
        ..ImageOptions::default()
    }
}

/// Reads `1024x768`. The service can also know words, for example `auto`.
fn pixels(size: &str) -> Option<ImageSize> {
    let (width, height) = size.split_once('x')?;
    Some(ImageSize::new(width.parse().ok()?, height.parse().ok()?))
}
