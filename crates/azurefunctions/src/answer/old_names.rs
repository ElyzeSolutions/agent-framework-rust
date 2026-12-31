//! The hint for callers that use an old name of a field.

use super::HttpReply;

/// Since this day the old names go away: 15 September 2026.
const DAY: &str = "@1789430400";
const GUIDE: &str = "https://github.com/microsoft/agent-framework-durable-extension/blob/main/docs/features/durable-agents/http-api-camelcase-migration.md";
const WARNING: &str = "299 - \"Deprecated agent HTTP field names are supported temporarily; use sessionId and waitForResponse.\"";

pub(super) fn add_hint(reply: &mut HttpReply) {
    reply.headers.extend([
        ("Deprecation", DAY.to_owned()),
        ("Link", format!("<{GUIDE}>; rel=\"deprecation\"")),
        ("Warning", WARNING.to_owned()),
    ]);
}
