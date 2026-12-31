//! Reads what the program `az` writes.

/// Takes the token out of a text.
#[must_use]
pub fn redact(text: &str, token: &str) -> String {
    if token.is_empty() {
        return text.to_owned();
    }
    text.replace(token, "[REDACTED]")
}

/// A line that a person wants to see.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Note {
    Progress(String),
    Error(String),
}

/// What `az` says, and what the developer reads.
const STEPS: [(&str, &str); 7] = [
    (
        "Creating ContainerAppEnvironment",
        "Setting up Container App Environment (this may take 2-3 minutes)...",
    ),
    (
        "Creating Azure Container Registry",
        "Creating Container Registry for your images...",
    ),
    (
        "No Log Analytics workspace",
        "Creating Log Analytics workspace for monitoring...",
    ),
    (
        "Building image",
        "Building Docker image (this may take several minutes)...",
    ),
    (
        "Pushing image",
        "Pushing image to Azure Container Registry...",
    ),
    ("Creating Container App", "Creating your Container App..."),
    (
        "Container app created",
        "Container app created successfully!",
    ),
];

pub(super) fn note(line: &str, resource_group: &str) -> Option<Note> {
    let progress = |text: &str| Some(Note::Progress(text.to_owned()));
    if line.contains("WARNING:") {
        if line.contains("Creating resource group") {
            let text = format!("Creating resource group '{resource_group}'...");
            return progress(&text);
        }
        if let Some((_, name)) = line.rsplit_once("Registering resource provider") {
            let name = name.trim().trim_end_matches("...");
            return progress(&format!("Registering Azure provider {name}..."));
        }
        let step = STEPS.iter().find(|(said, _)| line.contains(said));
        return step.and_then(|(_, text)| progress(text));
    }
    if line.contains("ERROR:") {
        return Some(Note::Error(line.to_owned()));
    }
    if line.contains("Step") && line.contains('/') {
        return progress(&format!("Docker build: {line}"));
    }
    app_address(line).and_then(|_| progress("Deployment URL generated!"))
}

/// The address of an app in the text, without a path.
fn app_address(line: &str) -> Option<String> {
    const END: &str = ".azurecontainerapps.io";
    let starts = line.match_indices("http").map(|(place, _)| place);
    starts
        .filter_map(|place| line.get(place..))
        .find_map(|text| {
            let (scheme, rest) = text.split_once("://")?;
            if !matches!(scheme, "http" | "https") {
                return None;
            }
            let is_name = |letter: char| letter.is_ascii_alphanumeric() || "-._".contains(letter);
            let name = rest.split(|letter| !is_name(letter)).next()?;
            let name = name.trim_end_matches('.');
            let is_app = name.strip_suffix(END).is_some_and(|app| !app.is_empty());
            is_app.then(|| format!("{scheme}://{name}"))
        })
}

/// The address of this app, when the line names it.
pub(super) fn address_of(line: &str, app_name: &str) -> Option<String> {
    let is_about = line.to_lowercase().contains("fqdn") || line.contains(app_name);
    if is_about { app_address(line) } else { None }
}
