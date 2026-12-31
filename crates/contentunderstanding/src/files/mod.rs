//! Finds the files in the messages of a person.

mod media;

use agent_framework_core::types::{Content, ContentKind, Message};
use bytes::Bytes;
use uuid::Uuid;

pub use media::MediaTypes;

use crate::Source;
use crate::client::one_line;

/// The most letters of a name.
const LONGEST_NAME: usize = 255;

/// A file that goes to the service.
pub(crate) struct NewFile {
    pub key: String,
    pub media_type: String,
    /// The analyzer that the message names for this file.
    pub analyzer: Option<String>,
    /// The pages or the time that the message names for this file.
    pub range: Option<String>,
    /// Nothing, when the data of the file has a mistake.
    pub source: Option<Source>,
}

/// Takes the files that the service can read out of the messages. All other parts stay.
pub(crate) fn take_files(messages: &mut [Message]) -> Vec<NewFile> {
    let mut files = Vec::new();
    for message in messages {
        message.contents.retain(|content| match new_file(content) {
            Some(file) => {
                files.push(file);
                false
            }
            None => true,
        });
    }
    files
}

fn new_file(content: &Content) -> Option<NewFile> {
    let media = content.as_media()?;
    let is_url = is_url(content);
    let given = media.media_type.as_deref().unwrap_or_default();
    let known = MediaTypes::known(given);
    if known.is_none() && !MediaTypes::says_nothing(given) {
        return None;
    }
    let data = || {
        let data = content.bytes();
        let data = data.inspect_err(|_| tracing::warn!("the data of a file is not base64"));
        data.ok().flatten().filter(|data| !data.is_empty())
    };
    let data = if is_url { None } else { data() };
    let media_type = known.or_else(|| {
        let name = given_name(content).or_else(|| url_name(content));
        MediaTypes::detect(data.as_deref().unwrap_or_default(), name)
    })?;
    let source = if is_url {
        Some(Source::Url(media.uri.clone()))
    } else {
        data.map(|data| Source::Bytes {
            data: Bytes::from(data),
            media_type: media_type.to_owned(),
        })
    };
    Some(NewFile {
        key: document_key(content),
        media_type: media_type.to_owned(),
        analyzer: property(content, "analyzer_id").map(str::to_owned),
        range: property(content, "content_range").map(str::to_owned),
        source,
    })
}

fn is_url(content: &Content) -> bool {
    matches!(&content.kind, ContentKind::Uri(media) if !media.uri.starts_with("data:"))
}

fn property<'a>(content: &'a Content, name: &str) -> Option<&'a str> {
    let text = content.additional_properties.get(name)?.as_str()?;
    (!text.trim().is_empty()).then_some(text)
}

fn given_name(content: &Content) -> Option<&str> {
    let own = || content.as_media()?.name.as_deref();
    property(content, "filename").or_else(own)
}

/// `report.pdf` in `https://example.com/report.pdf?v=1`.
fn url_name(content: &Content) -> Option<&str> {
    let address = &content.as_media().filter(|_| is_url(content))?.uri;
    let path = address.split(['?', '#']).next()?.trim_end_matches('/');
    let (_, name) = path.rsplit_once('/')?;
    (!name.is_empty()).then_some(name)
}

/// The name of a file in a session: the property `filename`, the name of the file, the end of its address, or a new name.
///
/// The model reads the name. So a control letter, a letter without a shape and a very long name cannot be in it.
#[must_use]
pub fn document_key(content: &Content) -> String {
    let name = given_name(content).or_else(|| url_name(content));
    let clean: String = name
        .unwrap_or_default()
        .chars()
        .filter(|letter| !letter.is_control() && !is_hidden(*letter))
        .collect();
    let clean = one_line(&clean, LONGEST_NAME);
    if clean.is_empty() {
        let id = Uuid::new_v4().simple().to_string();
        return format!("doc_{}", id.get(..8).unwrap_or_default());
    }
    clean
}

/// Letters that change how others look, or that nobody sees.
fn is_hidden(letter: char) -> bool {
    matches!(letter, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}
