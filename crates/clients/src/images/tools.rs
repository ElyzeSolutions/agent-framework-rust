//! The functions that the model calls, and the work behind them.

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_framework_core::types::{Content, Error, ErrorKind, FunctionCall, JsonMap, Result};
use agent_framework_core::{ModelCallInfo, Tool};
use agent_framework_media::image::{ImageGenerator, ImageOptions, ImageRequest};
use futures_util::stream::{self, StreamExt as _, TryStreamExt as _};
use serde_json::{Value, json};

use super::Change;
use super::view::{id_of, is_image};

const GENERATE: &str = "GenerateImage";
const EDIT: &str = "EditImage";
const LIST: &str = "GetImagesForEdit";

/// How many images of one answer the service makes at the same time.
const AT_ONCE: usize = 4;

pub(super) fn is_ours(name: &str) -> bool {
    [GENERATE, EDIT, LIST].contains(&name)
}

/// The call only looks: the reader does not see it.
pub(super) fn is_silent(name: &str) -> bool {
    name == LIST
}

pub(super) fn functions() -> [Tool; 3] {
    let prompt = json!({"type": "string", "description": "A detailed description of the image."});
    let object = |properties: Value, required: Value| json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false});
    [
        Tool::declaration(
            GENERATE,
            "Makes a new image from a description.",
            object(json!({"prompt": prompt}), json!(["prompt"])),
        ),
        Tool::declaration(
            EDIT,
            "Changes an image that is there, as the description says.",
            object(
                json!({
                    "prompt": prompt,
                    "imageId": {
                        "type": "string",
                        "description": format!("The id of the image, as in [image:id] or as {LIST} gives it."),
                    },
                }),
                json!(["prompt", "imageId"]),
            ),
        ),
        Tool::declaration(
            LIST,
            "Gives the ids of all images that can be changed.",
            object(json!({}), json!([])),
        ),
    ]
}

/// What one call gave.
pub(super) struct Made {
    pub(super) call_id: String,
    pub(super) images: Vec<Content>,
    /// The model reads this.
    pub(super) text: String,
    /// The reader sees nothing of this call.
    pub(super) is_silent: bool,
}

impl Made {
    /// The result for the model.
    pub(super) fn to_result(&self) -> Content {
        Content::function_result(self.call_id.clone(), self.text.clone())
    }
}

/// Makes images for one request.
pub(super) struct Workshop {
    pub(super) images: Arc<dyn ImageGenerator>,
    pub(super) change: Option<Arc<Change>>,
    pub(super) options: ImageOptions,
    pub(super) call: ModelCallInfo,
    /// All images of the conversation by their ids.
    pub(super) known: BTreeMap<String, Content>,
    /// How many calls are still possible.
    pub(super) left: usize,
}

/// What to do for one call.
enum Task {
    Say(String),
    Make(Box<ImageRequest>),
}

impl Workshop {
    /// Does all calls of one answer. The results have the order of the calls.
    pub(super) async fn work(&mut self, calls: &[FunctionCall]) -> Result<Vec<Made>> {
        let mut tasks = Vec::with_capacity(calls.len());
        for call in calls {
            let task = self.task(call);
            tasks.push((call.call_id.clone(), is_silent(&call.name), task));
        }
        let images = &self.images;
        let work = tasks
            .into_iter()
            .map(|(id, silent, task)| make(images, id, silent, task));
        let work: Vec<_> = work.collect();
        let made: Vec<Made> = stream::iter(work).buffered(AT_ONCE).try_collect().await?;
        let images = made.iter().flat_map(|made| &made.images);
        self.known
            .extend(images.map(|image| (id_of(image), image.clone())));
        Ok(made)
    }

    fn task(&mut self, call: &FunctionCall) -> Task {
        let Some(left) = self.left.checked_sub(1) else {
            return Task::Say("There can be no more images in this answer.".to_owned());
        };
        self.left = left;
        let arguments = call.arguments_map();
        let text = |name: &str| {
            arguments
                .get(name)
                .and_then(Value::as_str)
                .unwrap_or_default()
        };
        if call.name == LIST {
            let ids: Vec<_> = self.known.keys().collect();
            return Task::Say(json!(ids).to_string());
        }
        let prompt = text("prompt");
        if prompt.trim().is_empty() {
            return Task::Say("The call needs a prompt.".to_owned());
        }
        let mut request = ImageRequest::new(prompt).with_options(self.options.clone());
        if call.name == EDIT {
            // A model can copy the whole mark.
            let id = text("imageId").trim();
            let id = id.trim_start_matches("[image:").trim_end_matches(']');
            let Some(image) = self.known.get(id) else {
                return Task::Say(format!(
                    "There is no image with this id. {LIST} gives all ids."
                ));
            };
            request.originals.push(image.clone());
        }
        request.call = ModelCallInfo {
            run_id: Arc::clone(&self.call.run_id),
            deadline: self.call.deadline,
            stop: self.call.stop.clone(),
            ..ModelCallInfo::default()
        };
        if let Some(change) = &self.change {
            change(&mut request, &self.call);
        }
        Task::Make(Box::new(request))
    }
}

async fn make(
    generator: &Arc<dyn ImageGenerator>,
    call_id: String,
    is_silent: bool,
    task: Task,
) -> Result<Made> {
    let (images, text) = match task {
        Task::Say(text) => (Vec::new(), text),
        Task::Make(request) => match generator.generate(*request).await {
            Ok(response) => {
                let images = response.contents.into_iter().filter(is_image);
                let images: Vec<_> = images.collect();
                let text = said(&images);
                let usage = response.usage_details.map(|usage| json!(usage));
                (with_usage(images, usage), text)
            }
            Err(error) if error.kind() == ErrorKind::Cancelled => return Err(error),
            Err(error) => (Vec::new(), failed(&error)),
        },
    };
    Ok(Made {
        call_id,
        images,
        text,
        is_silent,
    })
}

fn said(images: &[Content]) -> String {
    if images.is_empty() {
        return "The service gave no image.".to_owned();
    }
    let ids: Vec<_> = images
        .iter()
        .map(|image| format!("[image:{}]", id_of(image)))
        .collect();
    format!("The person sees the image now: {}", ids.join(", "))
}

/// The text of an error can have private data, so neither the log nor the model gets it.
fn failed(error: &Error) -> String {
    tracing::warn!(kind = ?error.kind(), "The image service failed.");
    "The image could not be made.".to_owned()
}

/// The images have another price than the texts, so their counts stay with them.
fn with_usage(mut images: Vec<Content>, usage: Option<Value>) -> Vec<Content> {
    if let (Some(first), Some(usage)) = (images.first_mut(), usage) {
        let mut properties = JsonMap::new();
        properties.insert("usage_details".to_owned(), usage);
        first.additional_properties.extend(properties);
    }
    images
}
