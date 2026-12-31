"""The client of OpenAI and the Chat Completions API."""

import json

import openai
import pytest
from pydantic import BaseModel

from test_responses import PICTURE, SECRETS


def user(content) -> dict:
    return {"role": "user", "content": content}


def ask(client, content, **more):
    return client.chat.completions.create(model="any", messages=[user(content)], **more)


def test_a_whole_answer(client, strict):
    answer = strict(ask(client, "say Hello there"))
    [choice] = answer.choices
    assert (choice.message.role, choice.message.content) == ("assistant", "Hello there")
    assert choice.finish_reason == "stop"
    assert answer.usage.total_tokens == 15


@pytest.mark.parametrize("include_usage", [True, False])
def test_a_stream(client, strict, include_usage):
    chunks = [
        strict(chunk)
        for chunk in ask(
            client, "say Hello there", stream=True, stream_options={"include_usage": include_usage}
        )
    ]
    assert len({chunk.id for chunk in chunks}) == 1
    parts = [chunk.choices[0] for chunk in chunks if chunk.choices]
    assert parts[0].delta.role == "assistant"
    assert "".join(part.delta.content or "" for part in parts) == "Hello there"
    assert [part.finish_reason for part in parts if part.finish_reason] == ["stop"]
    counts = [chunk.usage.total_tokens for chunk in chunks if chunk.usage]
    assert counts == ([15] if include_usage else [])


@pytest.mark.parametrize("order", ["say Hello there", "weather Bern", "locate", "cut I am"])
def test_the_stream_helper_builds_the_answer(client, order):
    with client.chat.completions.stream(model="any", messages=[user(order)]) as stream:
        for _ in stream:
            pass
        made = stream.current_completion_snapshot.choices[0]
    whole = ask(client, order).choices[0]
    # A stream begins with an empty text, because nobody knows yet that only a call comes.
    assert (made.message.content or None) == whole.message.content
    assert made.finish_reason == whole.finish_reason
    names = lambda message: [call.function.name for call in message.tool_calls or []]
    assert names(made.message) == names(whole.message)


def test_a_tool_of_the_server(client):
    assert ask(client, "weather Bern").choices[0].message.content == "Result: Sunny in Bern"


def test_a_tool_that_the_caller_brings(trusted, strict):
    tool = {
        "type": "function",
        "function": {
            "name": "their_tool",
            "parameters": {"type": "object", "properties": {"text": {"type": "string"}}},
        },
    }
    messages = [user("theirs Hi")]
    asked = strict(trusted.chat.completions.create(model="any", messages=messages, tools=[tool]))
    [choice] = asked.choices
    assert choice.finish_reason == "tool_calls"
    [call] = choice.message.tool_calls
    assert (call.function.name, json.loads(call.function.arguments)) == ("their_tool", {"text": "Hi"})
    messages += [
        choice.message.to_dict(),
        {"role": "tool", "tool_call_id": call.id, "content": "done"},
    ]
    answer = trusted.chat.completions.create(model="any", messages=messages, tools=[tool])
    assert answer.choices[0].message.content == "Result: done"


def test_the_caller_brings_the_whole_conversation(client):
    messages = [
        {"role": "system", "content": "Be kind."},
        user("say one"),
        {"role": "assistant", "content": "one"},
        user("history"),
    ]
    answer = client.chat.completions.create(model="any", messages=messages)
    assert answer.choices[0].message.content == "say one | history"


def test_pictures(client):
    parts = [
        {"type": "text", "text": "look"},
        {"type": "image_url", "image_url": {"url": PICTURE}},
        {"type": "image_url", "image_url": {"url": "https://example.com/a.png"}},
    ]
    seen = ask(client, parts).choices[0].message.content.split(", ")
    assert [part.split()[0] for part in seen] == ["text", "data", "uri"]


class City(BaseModel):
    city: str


def test_a_typed_answer(trusted):
    messages = [user('say {"city": "Bern"}')]
    answer = trusted.chat.completions.parse(model="any", messages=messages, response_format=City)
    assert answer.choices[0].message.parsed == City(city="Bern")


def test_an_answer_that_is_cut(client):
    assert ask(client, "cut I am").choices[0].finish_reason == "length"


def test_errors(client, client_of):
    with pytest.raises(openai.AuthenticationError):
        ask(client_of("nobody"), "say Hello")
    with pytest.raises(openai.BadRequestError) as error:
        client.chat.completions.create(model="any", messages=[])
    assert error.value.type == "invalid_request_error"
    with pytest.raises(openai.InternalServerError) as error:
        ask(client, "fail")
    assert not any(secret in str(error.value) for secret in SECRETS)
    # The client raises the error that comes inside of a stream.
    with pytest.raises(openai.APIError) as error:
        list(ask(client, "break", stream=True))
    assert not any(secret in str(error.value) for secret in SECRETS)


def test_a_caller_who_goes_away(client, until, open_requests):
    before = open_requests()
    with ask(client, "forever", stream=True) as chunks:
        for chunk in chunks:
            if chunk.choices and chunk.choices[0].delta.content:
                break
        assert open_requests() == before + 1
    until(open_requests, lambda count: count == before)
