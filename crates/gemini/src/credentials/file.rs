//! The files with credentials.

use std::path::{Path, PathBuf};

use agent_framework_core::{Environment, Secret};
use serde_json::Value;

use super::{CredentialsError, needed, secret};

const TOKEN_URI: &str = "https://oauth2.googleapis.com/token";

pub(super) enum Login {
    /// A person who signed in with `gcloud`.
    Person(Person),
    /// A service account with a private key.
    Service(ServiceAccount),
}

pub(super) struct Person {
    pub(super) client_id: String,
    pub(super) client_secret: Secret,
    pub(super) refresh_token: Secret,
}

pub(super) struct ServiceAccount {
    pub(super) client_email: String,
    pub(super) private_key: Secret,
    pub(super) private_key_id: Option<String>,
    pub(super) token_uri: String,
}

/// Reads the file with the credentials. `None` when there is none.
pub(super) fn find(environment: &Environment) -> Result<Option<Login>, CredentialsError> {
    let variable = |name| environment.get(name).filter(|text| !text.is_empty());
    if let Some(path) = variable("GOOGLE_APPLICATION_CREDENTIALS") {
        return read(Path::new(&path)).map(Some);
    }
    let folder = variable("CLOUDSDK_CONFIG").map(PathBuf::from).or_else(|| {
        let windows = variable("APPDATA").filter(|_| cfg!(windows));
        let folder = windows.map(PathBuf::from);
        let folder = folder.or_else(|| Some(Path::new(&variable("HOME")?).join(".config")));
        folder.map(|folder| folder.join("gcloud"))
    });
    let path = folder.map(|folder| folder.join("application_default_credentials.json"));
    match path.filter(|path| path.is_file()) {
        Some(path) => read(&path).map(Some),
        None => Ok(None),
    }
}

fn read(path: &Path) -> Result<Login, CredentialsError> {
    let wrong = |what: &str| {
        let text = format!(
            "The file '{}' with credentials of Google {what}.",
            path.display()
        );
        CredentialsError::new(text)
    };
    // The file is small and local. It is read again for each new token, so a new file counts without a restart.
    let text = std::fs::read(path).map_err(|error| wrong("cannot be read").with_source(error))?;
    // The error of the parser could repeat a piece of a secret.
    let json: Value = serde_json::from_slice(&text).map_err(|_| wrong("is not JSON"))?;
    match json.get("type").and_then(Value::as_str) {
        Some("authorized_user") => Ok(Login::Person(Person {
            client_id: needed(&json, "client_id")?,
            client_secret: secret(&json, "client_secret")?,
            refresh_token: secret(&json, "refresh_token")?,
        })),
        Some("service_account") => Ok(Login::Service(ServiceAccount {
            client_email: needed(&json, "client_email")?,
            private_key: secret(&json, "private_key")?,
            private_key_id: needed(&json, "private_key_id").ok(),
            token_uri: needed(&json, "token_uri").unwrap_or_else(|_| TOKEN_URI.to_owned()),
        })),
        Some(other) => Err(wrong(&format!(
            "has the type '{other}', which this client does not know. Give the client its own credentials"
        ))),
        None => Err(wrong("has no field 'type'")),
    }
}
