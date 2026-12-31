//! What the model sees of the images of a conversation.

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{Content, ContentKind, Message, ToolOutput};

use crate::hash::hash_of_text;

/// Which images the model sees. It always reads the ids of all images.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ImageView {
    /// The images of the person. An image that the service made is only a name, because it would cost tokens in each later request.
    #[default]
    FromPerson,
    /// All images. An image that the service made becomes a normal image in the message of the model, and not each service accepts that.
    All,
    /// No image, for a model that reads only texts.
    Nothing,
}

/// The images that the messages have.
#[derive(Default)]
pub(super) struct View {
    images: BTreeMap<String, Content>,
}

impl View {
    pub(super) fn into_images(self) -> BTreeMap<String, Content> {
        self.images
    }

    /// Writes the names of the images into the messages. `has_tool`: the model can change images. Without the tool only the images that
    /// the service made change, because the model does not know their form.
    pub(super) fn hide(&mut self, messages: &mut MessageList, view: ImageView, has_tool: bool) {
        for index in 0..messages.entries().len() {
            let Some(entry) = messages.entries().get(index) else {
                break;
            };
            let must_change = |content: &Content| match &content.kind {
                ContentKind::ImageGenerationCall(_) | ContentKind::ImageGenerationResult(_) => true,
                _ => has_tool && is_image(content),
            };
            if !entry.message.contents.iter().any(must_change) {
                continue;
            }
            let old = Arc::clone(&entry.message);
            let mut contents = Vec::with_capacity(old.contents.len());
            for content in &old.contents {
                match &content.kind {
                    ContentKind::ImageGenerationCall(_) => {}
                    ContentKind::ImageGenerationResult(result) => {
                        let output = result.outputs.as_ref();
                        self.add_made(output, view, &mut contents);
                    }
                    _ if has_tool && is_image(content) => {
                        if view != ImageView::Nothing {
                            contents.push(content.clone());
                        }
                        contents.push(self.name(content));
                    }
                    _ => contents.push(content.clone()),
                }
            }
            if contents.is_empty() {
                // The call never got its result, for example because the reader left.
                contents.push(Content::text("The image was not made."));
            }
            // The entry stays the same one for the run.
            if let Some(entry) = messages.entries_mut().get_mut(index) {
                entry.message = Arc::new(Message {
                    contents,
                    ..Message::clone(&old)
                });
            }
        }
    }

    fn add_made(
        &mut self,
        output: Option<&ToolOutput>,
        view: ImageView,
        contents: &mut Vec<Content>,
    ) {
        let count = contents.len();
        for image in output.into_iter().flat_map(images_of) {
            if view == ImageView::All {
                contents.push(image.clone());
            }
            contents.push(self.name(image));
        }
        if contents.len() == count {
            contents.push(Content::text("The image was not made."));
        }
    }

    fn name(&mut self, image: &Content) -> Content {
        let id = id_of(image);
        let text = Content::text(format!("[image:{id}]"));
        self.images.insert(id, image.clone());
        text
    }
}

/// The images of a result, also in a list.
fn images_of(output: &ToolOutput) -> Vec<&Content> {
    match output {
        ToolOutput::Content(content) if is_image(content) => vec![content.as_ref()],
        ToolOutput::List(items) => items.iter().flat_map(images_of).collect(),
        _ => Vec::new(),
    }
}

pub(super) fn is_image(content: &Content) -> bool {
    content.has_top_level_media_type("image").unwrap_or(false)
}

/// The same image has the same id in each request. So the cache of the service can use the start of the request, and an id in an old
/// message of the model stays right.
pub(super) fn id_of(image: &Content) -> String {
    let uri = image.as_media().map_or("", |media| media.uri.as_str());
    let mut id = hash_of_text(uri);
    id.truncate(12);
    id
}
