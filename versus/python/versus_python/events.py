"""Checks events and answers of the fake model server with the types of the OpenAI SDK."""

from typing import Any

from openai.types.responses import Response, ResponseStreamEvent
from pydantic import BaseModel, TypeAdapter, ValidationError

EVENT: TypeAdapter[Any] = TypeAdapter(ResponseStreamEvent)
RESPONSE: TypeAdapter[Any] = TypeAdapter(Response)


def unknown_fields(value: Any, path: str) -> list[str]:
    """The SDK accepts fields that it does not know. A wrong name must not hide there."""
    if isinstance(value, BaseModel):
        found = [f"{path}.{name}: the SDK does not know this field" for name in value.model_extra or {}]
        for name in type(value).model_fields:
            found += unknown_fields(getattr(value, name), f"{path}.{name}")
        return found
    if isinstance(value, list):
        return [line for index, entry in enumerate(value) for line in unknown_fields(entry, f"{path}[{index}]")]
    return []


def check(sent: list[dict[str, Any]]) -> list[str]:
    problems: list[str] = []
    for entry in sent:
        adapter, value = (EVENT, entry["event"]) if "event" in entry else (RESPONSE, entry["response"])
        name = value.get("type", "response")
        try:
            problems += unknown_fields(adapter.validate_python(value), name)
        except ValidationError as error:
            problems.append(f"{name}: {error}")
    return list(dict.fromkeys(problems))
