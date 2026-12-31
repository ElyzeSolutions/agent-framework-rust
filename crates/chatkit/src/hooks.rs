//! How each kind of item becomes messages. A program can change each step.

use agent_framework_core::BoxFuture;
use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{
    Arguments, Content, ContentKind, Error, ErrorKind, FunctionCall, FunctionResult, JsonMap,
    Message, Result, Role,
};
use serde_json::Value;

use crate::types::{
    AssistantMessageItem, Attachment, ClientToolCallItem, ClientToolCallStatus, EndOfTurnItem,
    GeneratedImageItem, ItemKind, StructuredInputItem, Task, TaskItem, ThreadItem,
    UserMessageContent, UserMessageItem, UserMessageTag, WidgetItem, WorkflowItem,
};

/// Makes messages for an agent of the items of a thread.
///
/// Each function has a default, so a program writes only the ones that it wants to change. An empty list skips the item.
/// [`ThreadItemConverter`](crate::ThreadItemConverter) has only the defaults and can load files.
pub trait ConvertThreadItems: Send + Sync {
    /// Makes the content of a file. None skips it.
    ///
    /// The default knows only the address of the preview of an image. To give the agent the bytes, use
    /// [`ThreadItemConverter::with_loader`](crate::ThreadItemConverter::with_loader) or write this function.
    ///
    /// # Errors
    ///
    /// The address has a wrong form.
    fn attachment_to_message_content<'a>(
        &'a self,
        _item: &'a ThreadItem,
        attachment: &'a Attachment,
    ) -> BoxFuture<'a, Result<Option<Content>>> {
        Box::pin(std::future::ready(preview(attachment)))
    }

    /// A thing that the person named with `@`. A text goes into the text around it, another content cuts the text.
    fn tag_to_message_content(&self, tag: &UserMessageTag) -> Content {
        let name = tag.data.get("name").map(plain);
        let name = name.unwrap_or_else(|| tag.text.clone());
        Content::text(format!("<TAG>Name:{name}</TAG>"))
    }

    /// A message of a person: its text and its files. When it is the last item, a message with the marked text comes before it.
    ///
    /// # Errors
    ///
    /// A file has an address with a wrong form.
    fn user_message_to_input<'a>(
        &'a self,
        item: &'a ThreadItem,
        message: &'a UserMessageItem,
        is_last_message: bool,
    ) -> BoxFuture<'a, Result<Vec<Message>>> {
        Box::pin(async move {
            let mut contents = texts_of(self, message);
            for attachment in &message.attachments {
                if is_of_other_thread(attachment, item) {
                    tracing::warn!("a file of another thread was left out");
                    continue;
                }
                contents.extend(self.attachment_to_message_content(item, attachment).await?);
            }
            if contents.is_empty() {
                return Ok(Vec::new());
            }
            let quoted = message.quoted_text.as_deref().unwrap_or_default();
            let mut messages = Vec::new();
            if is_last_message && !quoted.is_empty() {
                let start = "The user is referring to this in particular:";
                messages.push(Message::user(format!("{start}\n{quoted}")));
            }
            messages.push(Message::new(Role::USER, contents));
            Ok(messages)
        })
    }

    /// A message of the assistant.
    ///
    /// # Errors
    ///
    /// The default has none.
    fn assistant_message_to_input<'a>(
        &'a self,
        _item: &'a ThreadItem,
        message: &'a AssistantMessageItem,
    ) -> BoxFuture<'a, Result<Vec<Message>>> {
        let texts = message.content.iter().map(|content| content.text.as_str());
        let messages = if message.content.is_empty() {
            Vec::new()
        } else {
            vec![Message::assistant(texts.collect::<String>())]
        };
        ready(messages)
    }

    /// A call of a tool in the browser, with its result. A call without an answer is skipped, because no model accepts it.
    ///
    /// # Errors
    ///
    /// The default has none.
    fn client_tool_call_to_input<'a>(
        &'a self,
        _item: &'a ThreadItem,
        call: &'a ClientToolCallItem,
    ) -> BoxFuture<'a, Result<Vec<Message>>> {
        if call.status == ClientToolCallStatus::Pending {
            return ready(Vec::new());
        }
        let arguments = Arguments::Text(json_of(&Value::Object(call.arguments.clone())));
        let output = call.output.as_ref().filter(|output| !output.is_null());
        let output = output.map_or_default(json_of);
        let asked = FunctionCall::new(&call.call_id, &call.name, arguments);
        let answered = FunctionResult::new(&call.call_id, vec![Content::text(output)]);
        ready(vec![
            Message::new(Role::ASSISTANT, vec![asked.into()]),
            Message::new(Role::TOOL, vec![answered.into()]),
        ])
    }

    /// The end of a turn. The default skips it, because it is only for the browser.
    ///
    /// # Errors
    ///
    /// The default has none.
    fn end_of_turn_to_input<'a>(
        &'a self,
        _item: &'a ThreadItem,
        _end: &'a EndOfTurnItem,
    ) -> BoxFuture<'a, Result<Vec<Message>>> {
        ready(Vec::new())
    }

    /// Questions to the person with the answers. Write this function to hide an answer from the model.
    ///
    /// # Errors
    ///
    /// The default has none.
    fn structured_input_to_input<'a>(
        &'a self,
        _item: &'a ThreadItem,
        input: &'a StructuredInputItem,
    ) -> BoxFuture<'a, Result<Vec<Message>>> {
        let line = |(question, answer): (&str, Option<&crate::types::StructuredInputAnswer>)| {
            let answer = match answer {
                None => "unanswered".to_owned(),
                Some(answer) if answer.skipped => "skipped".to_owned(),
                Some(answer) => answer.values.join(", "),
            };
            format!("- {question}: {answer}")
        };
        let questions = input.inputs.iter().filter_map(|input| input.question());
        let lines = questions.map(line).collect::<Vec<_>>().join("\n");
        let status = input.status.as_str();
        ready(vec![Message::user(format!(
            "A structured input request was displayed to the user with the following status: {status}\n<StructuredInput>\n{lines}\n\
             </StructuredInput>"
        ))])
    }

    /// An image that the assistant made. Write this function when only your program can read the address.
    ///
    /// # Errors
    ///
    /// The address has a wrong form.
    fn generated_image_to_input<'a>(
        &'a self,
        _item: &'a ThreadItem,
        image: &'a GeneratedImageItem,
    ) -> BoxFuture<'a, Result<Vec<Message>>> {
        let Some(image) = &image.image else {
            return ready(Vec::new());
        };
        let media_type = (!image.url.starts_with("data:")).then_some("image/*");
        let message = Content::uri(&image.url, media_type).map(|image| {
            let text = Content::text("The following image was generated by the agent.");
            vec![Message::new(Role::USER, vec![text, image])]
        });
        Box::pin(std::future::ready(message))
    }

    /// A note of the program for the model, as a system message. A value that is no text is written as JSON.
    fn hidden_context_to_input(&self, _item: &ThreadItem, content: &Value) -> Vec<Message> {
        let text = format!("<HIDDEN_CONTEXT>{}</HIDDEN_CONTEXT>", plain(content));
        vec![Message::system(text)]
    }

    /// One step. Only a step with a text of the program counts.
    fn task_to_input(&self, _item: &ThreadItem, task: &TaskItem) -> Vec<Message> {
        step(&task.task).into_iter().collect()
    }

    /// Some steps, each one as a message.
    fn workflow_to_input(&self, _item: &ThreadItem, workflow: &WorkflowItem) -> Vec<Message> {
        workflow.workflow.tasks.iter().filter_map(step).collect()
    }

    /// A part of a user interface, as JSON.
    fn widget_to_input(&self, item: &ThreadItem, widget: &WidgetItem) -> Vec<Message> {
        let json = json_of(&Value::Object(without_nulls(&widget.widget)));
        let id = &item.id;
        vec![Message::user(format!(
            "The following graphical UI widget (id: {id}) was displayed to the user:{json}"
        ))]
    }

    /// Makes messages of the items of one thread, in their order. An item of an unknown type is skipped.
    ///
    /// # Errors
    ///
    /// One of the functions failed, or the items are not all of one thread.
    fn to_agent_input<'a>(
        &'a self,
        items: &'a [ThreadItem],
    ) -> BoxFuture<'a, Result<Vec<Message>>> {
        mark_feature_used(features::CHATKIT);
        Box::pin(async move {
            if items
                .windows(2)
                .any(|pair| matches!(pair, [a, b] if a.thread_id != b.thread_id))
            {
                let text = "The items for one run must be of one thread.";
                return Err(Error::new(ErrorKind::InvalidValue, text));
            }
            let mut messages = Vec::new();
            for (place, item) in items.iter().enumerate() {
                let is_last = place + 1 == items.len();
                messages.extend(match &item.kind {
                    ItemKind::UserMessage(body) => {
                        self.user_message_to_input(item, body, is_last).await?
                    }
                    ItemKind::AssistantMessage(body) => {
                        self.assistant_message_to_input(item, body).await?
                    }
                    ItemKind::ClientToolCall(body) => {
                        self.client_tool_call_to_input(item, body).await?
                    }
                    ItemKind::EndOfTurn(body) => self.end_of_turn_to_input(item, body).await?,
                    ItemKind::StructuredInput(body) => {
                        self.structured_input_to_input(item, body).await?
                    }
                    ItemKind::GeneratedImage(body) => {
                        self.generated_image_to_input(item, body).await?
                    }
                    ItemKind::Widget(body) => self.widget_to_input(item, body),
                    ItemKind::Workflow(body) => self.workflow_to_input(item, body),
                    ItemKind::Task(body) => self.task_to_input(item, body),
                    ItemKind::HiddenContext(body) => {
                        self.hidden_context_to_input(item, &body.content)
                    }
                    ItemKind::SdkHiddenContext(body) => {
                        self.hidden_context_to_input(item, &Value::from(body.content.as_str()))
                    }
                    ItemKind::Unknown(_) => {
                        tracing::debug!("an item of an unknown type was skipped");
                        Vec::new()
                    }
                });
            }
            Ok(messages)
        })
    }
}

fn ready<'a>(messages: Vec<Message>) -> BoxFuture<'a, Result<Vec<Message>>> {
    Box::pin(std::future::ready(Ok(messages)))
}

/// The texts and tags of a message, in their order.
fn texts_of<C: ConvertThreadItems + ?Sized>(
    converter: &C,
    message: &UserMessageItem,
) -> Vec<Content> {
    let mut contents = Vec::new();
    let mut text = String::new();
    let close = |text: &mut String, contents: &mut Vec<Content>| {
        let whole = std::mem::take(text);
        if !whole.trim().is_empty() {
            contents.push(Content::text(whole.trim()));
        }
    };
    for part in &message.content {
        match part {
            UserMessageContent::Text(part) => text.push_str(&part.text),
            UserMessageContent::Tag(tag) => {
                let content = converter.tag_to_message_content(tag);
                if let ContentKind::Text(body) = &content.kind {
                    text.push_str(&body.text);
                } else {
                    close(&mut text, &mut contents);
                    contents.push(content);
                }
            }
            UserMessageContent::Unknown(_) => tracing::debug!("a part of a message was left out"),
        }
    }
    close(&mut text, &mut contents);
    contents
}

/// The browser sends the ids of its files. A file that was saved with another thread is not for this one.
fn is_of_other_thread(attachment: &Attachment, item: &ThreadItem) -> bool {
    let thread_id = attachment.thread_id();
    thread_id.is_some_and(|thread_id| thread_id != item.thread_id)
}

pub(crate) fn preview(attachment: &Attachment) -> Result<Option<Content>> {
    let Attachment::Image(image) = attachment else {
        return Ok(None);
    };
    if image.preview_url.is_empty() {
        return Ok(None);
    }
    Content::uri(&image.preview_url, Some(plain_type(&image.mime_type))).map(Some)
}

/// The browser wrote the type, and it becomes a part of an address. A text that is no type must not change the address.
pub(crate) fn plain_type(media_type: &str) -> &str {
    let named = media_type.split(';').next().unwrap_or_default().trim();
    let is_part = |letter: char| letter.is_ascii_alphanumeric() || "!#$&-^_.+/".contains(letter);
    let is_type = named.split('/').filter(|part| !part.is_empty()).count() == 2;
    if is_type && named.matches('/').count() == 1 && named.chars().all(is_part) {
        named
    } else {
        "application/octet-stream"
    }
}

fn step(task: &Task) -> Option<Message> {
    let Task::Custom(task) = task else {
        return None;
    };
    let title = task.title.as_deref().unwrap_or_default();
    let content = task.content.as_deref().unwrap_or_default();
    let text = match (title, content) {
        ("", "") => return None,
        ("", text) | (text, "") => text.to_owned(),
        (title, content) => format!("{title}: {content}"),
    };
    Some(Message::user(format!(
        "A message was displayed to the user that the following task was performed:\n<Task>\n{text}\n</Task>"
    )))
}

/// A text without quotes, and each other value as JSON.
fn plain(value: &Value) -> String {
    value.as_str().map_or_else(|| json_of(value), str::to_owned)
}

/// JSON on one line, with the keys in order: the same item always gives the same text, so the model service can use its cache.
fn json_of(value: &Value) -> String {
    let mut sorted = value.clone();
    sorted.sort_all_objects();
    sorted.to_string()
}

fn without_nulls(fields: &JsonMap) -> JsonMap {
    fn clean(value: &Value) -> Value {
        match value {
            Value::Object(fields) => Value::Object(without_nulls(fields)),
            Value::Array(items) => {
                let items = items.iter().filter(|item| !item.is_null());
                Value::Array(items.map(clean).collect())
            }
            other => other.clone(),
        }
    }
    let fields = fields.iter().filter(|(_, value)| !value.is_null());
    let fields = fields.map(|(name, value)| (name.clone(), clean(value)));
    fields.collect()
}
