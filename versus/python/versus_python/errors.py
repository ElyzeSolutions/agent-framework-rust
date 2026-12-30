"""Names errors in a way that does not depend on Python."""

import asyncio

from agent_framework import MiddlewareFailure, MiddlewareTermination
from agent_framework.exceptions import (
    AgentFrameworkException,
    ChatClientContentFilterException,
    ChatClientException,
    ChatClientInvalidRequestException,
    ResponseInvalidatedException,
)

# The first match counts, so a special error is before its base.
KINDS: list[tuple[type[BaseException], str]] = [
    (MiddlewareFailure, "middleware_failure"),
    (MiddlewareTermination, "middleware_termination"),
    (ChatClientInvalidRequestException, "invalid_request"),
    (ChatClientContentFilterException, "content_filter"),
    (ResponseInvalidatedException, "response_invalidated"),
    (ChatClientException, "model_request_failed"),
    (AgentFrameworkException, "framework"),
    (KeyError, "unknown_tool"),
    (asyncio.TimeoutError, "timeout"),
    (ValueError, "invalid_value"),
]


def describe(error: BaseException) -> dict[str, str]:
    kind = next((kind for base, kind in KINDS if isinstance(error, base)), "other")
    return {"kind": kind, "type": type(error).__name__, "text": str(error)}
