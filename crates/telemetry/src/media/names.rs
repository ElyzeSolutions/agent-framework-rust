//! The names that only these spans have.

/// The operation of the clients for images and speech.
pub(super) const GENERATE_CONTENT: &str = "generate_content";

pub(super) const REQUEST_OPTIONS: &str = "agent_framework.request.additional_properties";
pub(super) const RESPONSE_OPTIONS: &str = "agent_framework.response.additional_properties";

pub(super) const OUTPUT_TYPE: &str = "gen_ai.output.type";
pub(super) const IMAGE_WIDTH: &str = "gen_ai.request.image.width";
pub(super) const IMAGE_HEIGHT: &str = "gen_ai.request.image.height";

pub(super) const SESSION_KIND: &str = "gen_ai.realtime.session_kind";
pub(super) const VOICE: &str = "gen_ai.realtime.voice";
pub(super) const OUTPUT_MODALITIES: &str = "gen_ai.realtime.output_modalities";
pub(super) const RECEIVED_MODALITIES: &str = "gen_ai.realtime.received_modalities";

pub(super) const FILES_OPERATION: &str = "files.operation.name";
pub(super) const FILES_PROVIDER: &str = "files.provider.name";
pub(super) const FILES_ID: &str = "files.id";
pub(super) const FILES_MEDIA_TYPE: &str = "files.media_type";
pub(super) const FILES_COUNT: &str = "files.list.count";
pub(super) const FILE_NAME: &str = "file.name";
pub(super) const FILE_SIZE: &str = "file.size";
