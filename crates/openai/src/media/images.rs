//! The Images API.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Content, Error, ErrorKind, Raw, Result};
use agent_framework_media::image::{
    ImageFormat, ImageGenerator, ImageOptions, ImageRequest, ImageResponse,
};
use agent_framework_media::{FileData, ServiceInfo, extension_of};
use serde::Deserialize;
use serde_json::Value;

use super::connection::{Call, Connection, fields, until_stop, wrong};
use super::form;
use super::{client, usage};
use crate::client::Api;
use crate::response::RawJson;
use crate::response::errors::{error_of, failed};
use crate::response::json::is_said;

/// The settings of the Images API.
static IMAGES: Api = Api {
    openai_models: &["OPENAI_IMAGE_MODEL"],
    azure_models: &["AZURE_OPENAI_IMAGE_MODEL"],
    azure_version: "2025-04-01-preview",
    by_deployment: true,
};

/// Makes and changes images with the Images API. A clone is the same client.
///
/// A request with original images changes them. Each original must have its bytes inside: the service does not read an address.
///
/// ```no_run
/// use agent_framework_media::image::{ImageGenerator as _, ImageRequest};
/// use agent_framework_openai::media::OpenAiImageGenerator;
///
/// # async fn run() -> Result<(), agent_framework_core::types::Error> {
/// // The model and the key come from OPENAI_IMAGE_MODEL and OPENAI_API_KEY.
/// let generator = OpenAiImageGenerator::from_environment()?;
/// let response = generator.generate(ImageRequest::new("A lighthouse at night")).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct OpenAiImageGenerator(Arc<Connection>);

/// What a builder has only for the Images API.
#[derive(Debug, Default)]
pub struct ImagesApi(());

client!(
    OpenAiImageGenerator,
    OpenAiImageGeneratorBuilder,
    ImagesApi,
    &IMAGES,
    "make the images"
);

impl OpenAiImageGeneratorBuilder {
    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// A setting is missing, or two settings exclude each other.
    pub fn build(self) -> Result<OpenAiImageGenerator> {
        Ok(OpenAiImageGenerator(self.open()?.0))
    }
}

impl ImageGenerator for OpenAiImageGenerator {
    fn info(&self) -> &ServiceInfo {
        &self.0.info
    }

    fn generate(&self, request: ImageRequest) -> BoxFuture<'_, Result<ImageResponse>> {
        Box::pin(async move {
            let stop = request.call.stop.clone();
            until_stop(&stop, self.0.images(request)).await
        })
    }
}

impl Connection {
    async fn images(&self, request: ImageRequest) -> Result<ImageResponse> {
        let options = &request.options;
        let model = self.model(options.model.as_deref())?;
        let mut fields = fields(
            [
                ("model", Some(model.into())),
                ("prompt", Some(request.prompt.as_str().into())),
                ("n", options.count.map(Value::from)),
                ("size", options.size.map(|size| size.to_string().into())),
                ("output_format", output_format(options)?.map(Value::from)),
                (
                    "response_format",
                    response_format(options)?.map(Value::from),
                ),
            ],
            &options.extra,
        );
        let about = Call::new(&options.extra, &request.call);
        let sent = if request.originals.is_empty() {
            self.post("images/generations", Some(model), &fields, about)?
        } else {
            let mut form = form::of(&std::mem::take(&mut fields));
            // The older models know only the name without brackets.
            let name = match request.originals.len() {
                1 => "image",
                _ => "image[]",
            };
            for original in &request.originals {
                let file = FileData::from_content(original)?;
                form::add_file(&mut form, name, &file_name(&file), &file);
            }
            self.post_form("images/edits", Some(model), form, about)?
        };
        let raw = self.body(self.send(sent).await?).await?;
        read(raw, options).map_err(|error| self.explain(error))
    }
}

fn file_name(file: &FileData) -> String {
    let ending = || file.media_type.as_deref().and_then(extension_of);
    let name = file.name.clone().filter(|name| !name.is_empty());
    name.unwrap_or_else(|| format!("image.{}", ending().unwrap_or("png")))
}

/// The format of the file, for example `png`.
fn output_format(options: &ImageOptions) -> Result<Option<&str>> {
    let Some(media_type) = options.media_type.as_deref() else {
        return Ok(None);
    };
    let format = media_type.strip_prefix("image/");
    let format = format.ok_or_else(|| wrong("The media type of an image must start with image/."));
    format.map(Some)
}

fn response_format(options: &ImageOptions) -> Result<Option<&'static str>> {
    match options.format {
        None => Ok(None),
        Some(ImageFormat::Uri) => Ok(Some("url")),
        Some(ImageFormat::Data) => Ok(Some("b64_json")),
        Some(ImageFormat::Hosted) => Err(wrong("The Images API cannot keep an image as a file.")),
        Some(_) => Err(wrong("The Images API does not know this form of an image.")),
    }
}

#[derive(Deserialize)]
struct Answer {
    data: Option<Vec<Image>>,
    #[serde(default)]
    error: Value,
    output_format: Option<String>,
    #[serde(default)]
    usage: Value,
}

#[derive(Deserialize)]
struct Image {
    b64_json: Option<String>,
    url: Option<String>,
    revised_prompt: Option<String>,
}

fn read(raw: RawJson, options: &ImageOptions) -> Result<ImageResponse> {
    let answer: Answer = raw.parse()?;
    // A gateway can send an error with a status of success.
    if is_said(&answer.error) {
        return Err(failed(error_of(&answer.error)));
    }
    let images = answer.data.filter(|images| !images.is_empty());
    let images = images.ok_or_else(|| {
        let text = "The service gave no image.";
        Error::new(ErrorKind::IntegrationInvalidResponse, text)
    })?;
    let format = answer.output_format.map(|format| format!("image/{format}"));
    let media_type = format.or_else(|| options.media_type.clone());
    let media_type = media_type.unwrap_or_else(|| "image/png".to_owned());
    let contents = images.into_iter().map(|image| {
        let address = image
            .b64_json
            .map(|data| format!("data:{media_type};base64,{data}"));
        let address = address.or(image.url).ok_or_else(|| {
            let text = "The service gave an image without bytes and without an address.";
            Error::new(ErrorKind::IntegrationInvalidResponse, text)
        })?;
        let content = Content::uri(address, Some(&media_type))?;
        Ok(match image.revised_prompt {
            Some(prompt) => content.with_property("revised_prompt", prompt),
            None => content,
        })
    });
    Ok(ImageResponse {
        contents: contents.collect::<Result<_>>()?,
        usage_details: usage::read(&answer.usage),
        raw: Raw::new(raw),
    })
}
