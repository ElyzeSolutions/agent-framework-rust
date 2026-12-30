use serde::Serialize;

/// A file inside the message or on a server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct MediaContent {
    /// `data:image/png;base64,...` for the bytes themselves, or the address of the file.
    pub uri: String,
    /// The media type, for example `image/png`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    /// The name of the file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The id of the file at the provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_id: Option<String>,
}

/// A file at the provider.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct HostedFile {
    /// The id of the file.
    pub file_id: String,
    /// The media type.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    /// The name of the file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// A store for search at the provider.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct HostedVectorStore {
    /// The id of the store.
    pub vector_store_id: String,
}
