"""Reads the messages of a scenario."""

from typing import Any

from agent_framework import Content, Message


def read_messages(value: str | list[dict[str, Any]]) -> list[Message]:
    if isinstance(value, str):
        return [Message(role="user", contents=[value])]
    return [
        Message(
            role=entry["role"],
            contents=[entry["text"]] if "text" in entry else [Content.from_dict(part) for part in entry["contents"]],
        )
        for entry in value
    ]
