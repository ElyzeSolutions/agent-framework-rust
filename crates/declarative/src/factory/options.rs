//! The options of a model as the options of a request.

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{ChatOptions, ResponseFormat, ToolChoice};

use crate::definition::{ModelDefinition, plain};
use crate::value::{Number, Record, Value};

/// The options for the agent. A field that the definition knows wins against the same option by another name.
pub(super) fn chat_options(model: Option<&ModelDefinition>) -> Result<ChatOptions> {
    let mut options = ChatOptions::default();
    let Some(from) = model.and_then(|model| model.options.as_ref()) else {
        return Ok(options);
    };
    for (name, value) in from
        .additional
        .iter()
        .filter(|(_, value)| !value.is_blank())
    {
        add(&mut options, name, value)?;
    }
    macro_rules! typed {
        ($($to:ident: $from:ident)*) => {
            $(if from.$from.is_some() { options.$to = from.$from; })*
        };
    }
    typed! {
        frequency_penalty: frequency_penalty
        presence_penalty: presence_penalty
        max_tokens: max_output_tokens
        temperature: temperature
        top_p: top_p
        seed: seed
        allow_multiple_tool_calls: allow_multiple_tool_calls
    }
    if !from.stop_sequences.is_empty() {
        options.stop = Some(from.stop_sequences.clone());
    }
    Ok(options)
}

/// Adds an option by the name that the author wrote. An option that the framework does not know goes to the service as it is.
fn add(options: &mut ChatOptions, name: &str, value: &Value) -> Result<()> {
    let read = Read { name, value };
    match plain(name).as_str() {
        "temperature" => options.temperature = Some(read.number()?.as_f64()),
        "topp" => options.top_p = Some(read.number()?.as_f64()),
        "frequencypenalty" => options.frequency_penalty = Some(read.number()?.as_f64()),
        "presencepenalty" => options.presence_penalty = Some(read.number()?.as_f64()),
        "maxtokens" | "maxoutputtokens" => options.max_tokens = Some(read.whole()?),
        "seed" => options.seed = Some(read.whole()?),
        "stop" | "stopsequences" => options.stop = Some(read.texts()?),
        "user" => options.user = Some(read.text()?),
        "store" => options.store = Some(read.boolean()?),
        "conversationid" => options.conversation_id = Some(read.text()?),
        "allowmultipletoolcalls" => options.allow_multiple_tool_calls = Some(read.boolean()?),
        "metadata" => options.metadata = read.record()?.to_json(),
        "logitbias" => {
            for (token, value) in read.record()?.iter() {
                let bias = Read { name, value }.number()?.as_f64();
                options.logit_bias.insert(token.to_owned(), bias);
            }
        }
        "chattoolmode" | "toolmode" | "toolchoice" => options.tool_choice = read.tool_choice()?,
        "responseformat" => options.response_format = Some(read.response_format()?),
        // The model and the tools have their own place in a definition, where the program checks them.
        "model" | "modelid" | "tools" => {
            tracing::warn!("The option {name:?} of a definition has no effect");
        }
        _ => {
            options.extra.insert(name.to_owned(), value.to_json());
        }
    }
    Ok(())
}

/// One option.
#[derive(Clone, Copy)]
struct Read<'a> {
    name: &'a str,
    value: &'a Value,
}

impl<'a> Read<'a> {
    fn number(self) -> Result<Number> {
        self.value.as_number().ok_or_else(|| self.wrong("a number"))
    }

    fn whole<T: TryFrom<i64>>(self) -> Result<T> {
        let whole = self.number()?.as_i64();
        let whole = whole.and_then(|number| T::try_from(number).ok());
        whole.ok_or_else(|| self.wrong("a whole number in its limits"))
    }

    fn boolean(self) -> Result<bool> {
        self.value
            .as_bool()
            .ok_or_else(|| self.wrong("true or false"))
    }

    fn text(self) -> Result<String> {
        let text = self.value.as_text().map(str::to_owned);
        text.ok_or_else(|| self.wrong("a text"))
    }

    fn texts(self) -> Result<Vec<String>> {
        if let Some(text) = self.value.as_text() {
            return Ok(vec![text.to_owned()]);
        }
        let texts = self.value.as_table().map(|table| {
            let texts = table.iter().map(|text| text.as_text().map(str::to_owned));
            texts.collect::<Option<Vec<_>>>()
        });
        texts.flatten().ok_or_else(|| self.wrong("a list of texts"))
    }

    fn record(self) -> Result<&'a Record> {
        self.value.as_record().ok_or_else(|| self.wrong("a map"))
    }

    /// `auto`, `none`, `required`, a map as in Python, or the name of the tool that the model must call.
    fn tool_choice(self) -> Result<Option<ToolChoice>> {
        match self.value.as_text() {
            Some("require_any") => Ok(Some(ToolChoice::REQUIRED)),
            Some(name) if !matches!(name, "auto" | "none" | "required") => {
                Ok(Some(ToolChoice::function(name)))
            }
            _ => ToolChoice::from_json(&self.value.to_json()),
        }
    }

    fn response_format(self) -> Result<ResponseFormat> {
        match (self.value, self.value.as_text()) {
            (_, Some("text")) => Ok(ResponseFormat::Text),
            (_, Some("json" | "json_object")) => Ok(ResponseFormat::JsonObject),
            (Value::Record(record), _) => Ok(ResponseFormat::Other(record.to_json())),
            _ => Err(self.wrong("`text`, `json_object` or a map")),
        }
    }

    fn wrong(self, wanted: &str) -> Error {
        let text = format!("The option {:?} must be {wanted}", self.name);
        Error::new(ErrorKind::InvalidValue, text)
    }
}
