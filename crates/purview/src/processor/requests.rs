//! Makes one request for each content of the messages.

use std::time::{SystemTime, UNIX_EPOCH};

use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use serde_json::Value;
use uuid::Uuid;

use super::content::contents;
use crate::model::{
    Activity, ActivityMetadata, AppMetadata, ContentEntry, ContentToProcess, DeviceMetadata,
    OperatingSystem, PolicyLocation, ProcessContentRequest, ProtectedAppMetadata,
};
use crate::{PurviewFailure, PurviewSettings, TokenInfo};

const UNKNOWN: &str = "Unknown";
/// From the year 1 to 1970, in steps of 100 nanoseconds. The service counts in this way.
const TICKS_TO_1970: i64 = 621_355_968_000_000_000;

/// Who asks for what.
pub(super) struct Question<'a> {
    pub(super) messages: &'a [&'a Message],
    pub(super) activity: &'a Activity,
    pub(super) session_id: Option<&'a str>,
    pub(super) user_id: Option<&'a str>,
}

/// The requests for the messages, and the person of the last message.
pub(super) fn requests(
    question: &Question<'_>,
    settings: &PurviewSettings,
    token: &TokenInfo,
    now: SystemTime,
) -> Result<(Vec<ProcessContentRequest>, String)> {
    let tenant = token.tenant_id.as_ref().or(settings.tenant_id.as_ref());
    let tenant = tenant
        .filter(|tenant| is_guid(tenant))
        .ok_or_else(|| missing("Tenant id required or must be inferable from credential"))?;
    // The person of the token wins, then the one that the caller found before.
    let given = question.user_id.filter(|user| is_guid(user));
    let one_for_all = token.user_id.as_deref().or(given);
    let mut users = question
        .messages
        .iter()
        .filter_map(|message| user_of(message));
    // The first messages can be from the program. They belong to the first person that is there.
    let user = one_for_all.or_else(|| users.next());
    let mut user = user.filter(|user| is_guid(user)).ok_or_else(|| {
        missing(
            "No user id provided or inferred for Purview request. Please provide an Entra user id in each message, pass a user id to \
             the processor, or configure the credential to authenticate to an Entra user.",
        )
    })?;
    let mut all = Vec::new();
    let mut ticks = ticks(now);
    for message in question.messages {
        if one_for_all.is_none() {
            // An answer or a result has no person. It belongs to the last one before it.
            user = user_of(message).unwrap_or(user);
        }
        let new_id = || Uuid::new_v4().to_string();
        let id = message.message_id.clone().unwrap_or_else(new_id);
        let session = question.session_id.map_or_else(new_id, str::to_owned);
        let correlation_id = format!("{session}@AF");
        for (index, content) in contents(message)?.into_iter().enumerate() {
            let identifier = match index {
                0 => id.clone(),
                _ => format!("{id}-{index}"),
            };
            let name = format!("Agent Framework Message {id}");
            let mut entry = ContentEntry::conversation(identifier, content, name);
            entry.correlation_id = Some(correlation_id.clone());
            entry.sequence_number = Some(ticks);
            ticks = ticks.saturating_add(1);
            let content = to_process(
                entry,
                question.activity,
                settings,
                location(settings, token)?,
            );
            let mut request = ProcessContentRequest::new(content, user, tenant);
            request.correlation_id.clone_from(&correlation_id);
            all.push(request);
        }
    }
    Ok((all, user.to_owned()))
}

fn to_process(
    entry: ContentEntry,
    activity: &Activity,
    settings: &PurviewSettings,
    application_location: PolicyLocation,
) -> ContentToProcess {
    let or_unknown = |text: Option<&str>| {
        let text = text.filter(|text| !text.trim().is_empty());
        text.unwrap_or(UNKNOWN).to_owned()
    };
    let name = or_unknown(Some(&settings.app_name));
    let version = or_unknown(settings.app_version.as_deref());
    ContentToProcess {
        content_entries: vec![entry],
        activity_metadata: ActivityMetadata {
            activity: activity.clone(),
        },
        device_metadata: DeviceMetadata {
            ip_address: None,
            operating_system_specifications: Some(OperatingSystem {
                platform: UNKNOWN.to_owned(),
                version: UNKNOWN.to_owned(),
            }),
        },
        integrated_app_metadata: AppMetadata {
            name: name.clone(),
            version: version.clone(),
        },
        protected_app_metadata: ProtectedAppMetadata {
            name,
            version,
            application_location,
        },
    }
}

fn location(settings: &PurviewSettings, token: &TokenInfo) -> Result<PolicyLocation> {
    if let Some(location) = &settings.app_location {
        return Ok(location.policy_location());
    }
    let client = token.client_id.as_ref();
    let client = client.ok_or_else(|| missing("App location not provided or inferable"))?;
    Ok(PolicyLocation::new(PolicyLocation::APPLICATION, client))
}

/// The person that a message names: its property, or the name of the author when it is an id.
fn user_of(message: &Message) -> Option<&str> {
    let names = ["user_id", "userId"].into_iter();
    let ids = names.filter_map(|name| {
        message
            .additional_properties
            .get(name)
            .and_then(Value::as_str)
    });
    ids.chain(message.author_name.as_deref())
        .find(|id| is_guid(id))
}

fn is_guid(id: &str) -> bool {
    Uuid::parse_str(id).is_ok()
}

fn ticks(now: SystemTime) -> i64 {
    let since = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let ticks = i64::try_from(since.as_nanos() / 100).unwrap_or_default();
    ticks.saturating_add(TICKS_TO_1970)
}

fn missing(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text).with_detail(PurviewFailure::Request)
}
