//! Turns the messages of a program into events of the service.

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Letters, Result, spaced_json};
use agent_framework_core::{AllowedTools, Tool, ToolChoice, ToolRunner};
use agent_framework_media::realtime::{
    AudioFormat, ClientAction, ClientMessage, RealtimeOptions, RealtimeResponseOptions,
    SessionKind, TranscriptionOptions, VoiceDetection,
};
use serde_json::Value;

use super::items;
use crate::media::connection::body_fields;
use crate::request::item::Item;
use crate::request::tools::{plain_choice, sorted};

/// The event as JSON text.
pub(super) fn event(message: &ClientMessage) -> Result<String> {
    let event = match &message.action {
        ClientAction::UpdateSession(options) => {
            Item::new("session.update").with("session", session(options)?)
        }
        ClientAction::AddItem { item, after } => Item::new("conversation.item.create")
            .maybe("previous_item_id", after.as_deref())
            .with("item", items::write(item)?),
        ClientAction::Respond(options) => {
            let options = response(options)?;
            let options = Some(options).filter(|options| !options.is_empty());
            Item::new("response.create").maybe("response", options)
        }
        ClientAction::AppendAudio(audio) => {
            Item::new("input_audio_buffer.append").with("audio", items::sound(audio)?)
        }
        ClientAction::CommitAudio => Item::new("input_audio_buffer.commit"),
        ClientAction::Raw(event) => return text(event.clone(), message),
        _ => return Err(items::unknown("This message")),
    };
    text(event.into_map(), message)
}

fn text(mut event: JsonMap, message: &ClientMessage) -> Result<String> {
    if let Some(id) = &message.id {
        event
            .entry("event_id")
            .or_insert_with(|| id.as_str().into());
    }
    Ok(serde_json::to_string(&event)?)
}

/// Collects fields, and leaves out the empty objects.
#[derive(Default)]
struct Object(JsonMap);

impl Object {
    fn set(&mut self, name: &str, value: Option<impl Into<Value>>) {
        if let Some(value) = value {
            self.0.insert(name.to_owned(), value.into());
        }
    }

    fn put(&mut self, name: &str, object: Self) {
        self.set(name, Some(object.0).filter(|object| !object.is_empty()));
    }

    /// The open options win. An object joins the one with the same name.
    fn finish(mut self, extra: &JsonMap) -> JsonMap {
        join(&mut self.0, body_fields(extra));
        self.0
    }
}

fn join<'a>(all: &mut JsonMap, later: impl IntoIterator<Item = (&'a String, &'a Value)>) {
    for (name, value) in later {
        match (all.get_mut(name), value) {
            (Some(Value::Object(known)), Value::Object(value)) => join(known, value),
            _ => {
                all.insert(name.clone(), value.clone());
            }
        }
    }
}

fn session(options: &RealtimeOptions) -> Result<JsonMap> {
    let is_transcription = options.kind == SessionKind::TRANSCRIPTION;
    let mut input = Object::default();
    input.set("format", options.input_format.as_ref().map(format));
    input.set("transcription", options.transcription.as_ref().map(writer));
    let detection = options.voice_detection.as_ref();
    let detection = detection.map(|detection| turns(*detection, is_transcription));
    input.set("turn_detection", detection);
    let mut audio = Object::default();
    audio.put("input", input);
    let kind = match options.kind.as_str() {
        "conversation" => "realtime",
        other => other,
    };
    let mut all = Object::default();
    all.set("type", Some(kind));
    if !is_transcription {
        audio.put(
            "output",
            output(options.output_format.as_ref(), options.voice.as_deref()),
        );
        all.set("model", options.model.as_deref());
        all.set("instructions", options.instructions.as_deref());
        all.set("max_output_tokens", options.max_output_tokens);
        all.set("output_modalities", modalities(&options.output_modalities));
        add_tools(
            &mut all,
            options.tool_choice.as_ref(),
            options.tools.as_deref(),
        )?;
    }
    all.put("audio", audio);
    Ok(all.finish(&options.extra))
}

fn response(options: &RealtimeResponseOptions) -> Result<JsonMap> {
    let mut audio = Object::default();
    audio.put(
        "output",
        output(options.output_format.as_ref(), options.voice.as_deref()),
    );
    let mut all = Object::default();
    all.put("audio", audio);
    let conversation = options.is_outside_conversation;
    let conversation = conversation.map(|outside| if outside { "none" } else { "auto" });
    all.set("conversation", conversation);
    let items = options.items.as_ref();
    let items = items.map(|items| items.iter().map(items::write).collect::<Result<Vec<_>>>());
    all.set("input", items.transpose()?);
    all.set("instructions", options.instructions.as_deref());
    all.set("max_output_tokens", options.max_output_tokens);
    all.set("output_modalities", modalities(&options.output_modalities));
    add_tools(
        &mut all,
        options.tool_choice.as_ref(),
        options.tools.as_deref(),
    )?;
    let mut metadata = Object::default();
    for (name, value) in &options.metadata {
        metadata.set(name, Some(as_text(value)));
    }
    all.put("metadata", metadata);
    Ok(all.finish(&options.extra))
}

/// The service takes only texts.
fn as_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => spaced_json(other, Letters::Unicode, false),
    }
}

fn output(sound: Option<&AudioFormat>, voice: Option<&str>) -> Object {
    let mut output = Object::default();
    output.set("format", sound.map(format));
    output.set("voice", voice);
    output
}

fn modalities(names: &[String]) -> Option<Vec<String>> {
    Some(names.to_vec()).filter(|names| !names.is_empty())
}

fn format(format: &AudioFormat) -> JsonMap {
    // The formats of telephones have one rate, and the service takes no other field.
    let has_rate = !matches!(format.media_type.as_str(), "audio/pcmu" | "audio/pcma");
    let rate = has_rate.then_some(format.sample_rate);
    let item = Item::new(&format.media_type).maybe("rate", rate);
    item.into_map()
}

fn writer(options: &TranscriptionOptions) -> JsonMap {
    let mut all = Object::default();
    all.set("model", options.model.as_deref());
    all.set("language", options.language.as_deref());
    all.set("prompt", options.prompt.as_deref());
    all.0
}

/// `null` turns the detection off.
fn turns(detection: VoiceDetection, is_transcription: bool) -> Value {
    if !detection.is_enabled {
        return Value::Null;
    }
    let item = Item::new("server_vad");
    if is_transcription {
        // Nobody answers there, so nobody can be interrupted.
        return item.into();
    }
    item.with("create_response", true)
        .with("interrupt_response", detection.allows_interruption)
        .into()
}

/// This API cannot choose between some of the tools. So it gets only the allowed ones.
fn add_tools(all: &mut Object, choice: Option<&ToolChoice>, tools: Option<&[Tool]>) -> Result<()> {
    let allowed = AllowedTools::new(choice);
    if allowed.is_limited() && tools.is_none() {
        let text = "The Realtime API cannot allow only some of the tools that a session has. Send the allowed tools with the choice.";
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    let tools = tools.map(|tools| write_tools(tools.iter().filter(|tool| allowed.has(tool))));
    let is_empty = tools.as_ref().is_some_and(Vec::is_empty);
    allowed.check(is_empty)?;
    all.set("tool_choice", choice.map(plain_choice));
    all.set("tools", tools);
    Ok(())
}

fn write_tools<'a>(tools: impl Iterator<Item = &'a Tool>) -> Vec<Value> {
    let write = |tool: &Tool| match tool.runner() {
        ToolRunner::Service(json) => Value::Object(JsonMap::clone(json)),
        ToolRunner::Local(_) | ToolRunner::Host => {
            let spec = tool.spec();
            let parameters = sorted(&spec.parameters).into_iter();
            Item::new("function")
                .with("name", spec.name.as_str())
                .with("description", spec.description.as_str())
                .with("parameters", parameters.collect::<JsonMap>())
                .into()
        }
    };
    tools.map(write).collect()
}
