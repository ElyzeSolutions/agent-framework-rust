# /// script
# requires-python = ">=3.13"
# dependencies = ["agent-framework-core==1.29.0", "agent-framework-openai==1.19.1"]
# ///
"""Writes `python_completions.json`: requests and answers of the Chat Completions API, and what the Python version makes of them.

Run it with `uv run crates/openai/tests/own/python_completions.py`. It sends nothing.
"""

import asyncio
import json
from pathlib import Path
from unittest.mock import patch

from agent_framework import Content, Message
from agent_framework.openai import OpenAIChatCompletionClient
from openai.types.chat import ChatCompletion, ChatCompletionChunk


def text(value, **more):
    return {"type": "text", "text": value, **more}


def props(**properties):
    return {"additional_properties": properties}


def said(role, *contents, **more):
    return {"role": role, "contents": [text(c) if isinstance(c, str) else c for c in contents], **more}


def user(*contents, **more):
    return said("user", *contents, **more)


def assistant(*contents, **more):
    return said("assistant", *contents, **more)


def call(call_id="call_1", name="f", arguments="{}", **more):
    return {"type": "function_call", "call_id": call_id, "name": name, "arguments": arguments, **more}


def result(call_id="call_1", value="ok", **more):
    items = [text(value)] if isinstance(value, str) else None
    return {"type": "function_result", "call_id": call_id, "result": value, "items": items, **more}


def thought(value="thinking", **more):
    return {"type": "text_reasoning", "text": value, **more}


def secret(details, **more):
    return {"type": "text_reasoning", "protected_data": json.dumps(details), **more}


def uri(value, media_type, **more):
    return {"type": "uri", "uri": value, "media_type": media_type, **more}


def data(media_type, **more):
    return {"type": "data", "uri": f"data:{media_type};base64,AAAA", "media_type": media_type, **more}


def tool(name="f"):
    schema = {"type": "object", "properties": {"b": {"type": "string"}, "a": {"type": "integer"}}, "required": ["b"]}
    return {"type": "function", "function": {"name": name, "description": "Does it.", "parameters": schema}}


REFUSAL = props(model_output_kind="refusal")
MARK = props(prompt_cache_breakpoint={"mode": "explicit"})
IMAGE = uri("https://x.test/a.png", "image/png")

REQUESTS = {
    "a conversation with a call": (
        [said("system", "rules"), user("hi"), assistant("one", call(), "two"), said("tool", result()), user("more")],
        {},
    ),
    "two texts of a person": ([user("a", "b")], {}),
    "two texts of the model": ([assistant("a", "b")], {}),
    "a text, a call, a text and a call": ([assistant("a", call("1"), "b", call("2"))], {}),
    "a call, a text and a text": ([assistant(call(), "a", "b")], {}),
    "an empty text": ([user("", "a")], {}),
    "only an empty text": ([user(""), user("x")], {}),
    "an empty system text": ([said("system", ""), user("x")], {}),
    "a blank system text": ([said("system", " "), user("x")], {}),
    "a system message with an image": ([said("system", "a", IMAGE), user("x")], {}),
    "a system message with a mark": ([said("system", text("a", **MARK), "b"), user("x")], {}),
    "a system message in the middle": ([user("a"), said("system", "rules"), user("b")], {}),
    "another role": ([said("critic", "a")], {}),
    "a text and an image": ([user("a", IMAGE, "b")], {}),
    "an image of the model": ([assistant("a", IMAGE, "b", call())], {}),
    "a mark on one of two texts": ([user("a", text("b", **MARK))], {}),
    "a call of a person": ([user("a", call(), "b")], {}),
    "a call of a tool message": ([said("tool", call())], {}),
    "a call with an object": ([assistant(call(arguments={"b": 1, "a": "é"}))], {}),
    "a call without arguments": ([assistant(call(arguments=None))], {}),
    "a call with an empty text": ([assistant(call(arguments=""))], {}),
    "a result of a person": ([user("a", result(), "b")], {}),
    "a result of the model": ([assistant("a", call(), result(), "b")], {}),
    "two results": ([said("tool", result("1"), result("2", "no"))], {}),
    "a result with a text beside it": ([said("tool", result(), "x")], {}),
    "a result without a value": ([said("tool", result(value=None))], {}),
    "a result with more texts": (
        [said("tool", {**result(), "items": [text("a"), text(""), text("b")]})],
        {},
    ),
    "a result with only an image": ([said("tool", {**result(value=""), "items": [IMAGE]})], {}),
    "a result with a name": ([said("tool", result(), author_name="Bob")], {}),
    "a thought before a text": ([assistant(thought(), "a")], {}),
    "a thought after a text": ([assistant("a", thought())], {}),
    "a thought between two texts": ([assistant("a", thought(), "b")], {}),
    "a thought before a call": ([assistant(thought(), call())], {}),
    "an empty thought": ([assistant(thought(""), "a")], {}),
    "a thought without anything": ([assistant({"type": "text_reasoning"}, "a")], {}),
    "a thought with a text and details": ([assistant(secret([1], text="thinking"), "a")], {}),
    "details before a thought": ([assistant(secret([1]), thought(), "a")], {}),
    "two details": ([assistant(secret([1]), secret([2]), "a")], {}),
    "details around a text": ([assistant(secret([1]), "a", secret([2]))], {}),
    "details before a result": ([assistant(secret([1]), result())], {}),
    "details after a result": ([assistant("a", result(), secret([1]))], {}),
    "details that are null": ([assistant(secret(None), "a")], {}),
    "details in the message": ([assistant("a", call(), additional_properties={"reasoning_details": [1]})], {}),
    "details in the message and in a content": (
        [assistant("a", secret([2]), additional_properties={"reasoning_details": [1]})],
        {},
    ),
    "a refusal and a call": ([assistant(text("no", **REFUSAL), call())], {}),
    "a call and a refusal": ([assistant(call(), text("no", **REFUSAL))], {}),
    "two refusals": ([assistant(text("no", **REFUSAL), text("never", **REFUSAL))], {}),
    "a refusal and an image": ([assistant("a", IMAGE, text("no", **REFUSAL))], {}),
    "a refusal and a result": ([assistant("a", result(), "b", text("no", **REFUSAL))], {}),
    "a refusal and details": ([assistant(secret([1]), text("no", **REFUSAL))], {}),
    "a refusal with a name": ([assistant(text("no", **REFUSAL), author_name="Bob")], {}),
    "a refusal with a mark": (
        [assistant(text("a", **MARK), text("no", **REFUSAL))],
        {},
    ),
    "a refusal in a system message": ([said("system", text("no", **REFUSAL)), user("x")], {}),
    "an error": ([assistant({"type": "error", "message": "x"}, "a")], {}),
    "a file on the web": ([user(uri("https://x.test/a.pdf", "application/pdf"), "a")], {}),
    "an image type in large letters": ([user(uri("https://x.test/a", "IMAGE/PNG"))], {}),
    "a sound on the web": ([user(uri("https://x.test/a.wav", "audio/wav"))], {}),
    "a sound with a codec": ([user(data("audio/wav;codecs=1"))], {}),
    "a sound with a mark": ([user({**data("audio/wav"), **MARK})], {}),
    "a file with a mark": ([user({**data("application/pdf"), **MARK})], {}),
    "a video": ([user(data("video/mp4"), "x")], {}),
    "instructions": ([user("hi")], {"instructions": "rules"}),
    "blank instructions": ([user("hi")], {"instructions": " "}),
    "a list of instructions": ([user("hi")], {"instructions": ["a", "b"]}),
    "a list with one blank text": ([user("hi")], {"instructions": ["a", "", "b"]}),
    "instructions that are there": ([said("system", "a"), user("hi")], {"instructions": ["a", "b"]}),
    "instructions and another system text": ([said("system", "x"), user("hi")], {"instructions": "a"}),
    "options with numbers": (
        [user("hi")],
        {
            "temperature": 0.5,
            "top_p": 1.0,
            "max_tokens": 5,
            "seed": 1,
            "frequency_penalty": 0.1,
            "presence_penalty": -0.1,
            "logit_bias": {"5": 1},
        },
    ),
    "options with texts": (
        [user("hi")],
        {
            "user": "u",
            "store": True,
            "metadata": {"a": "b"},
            "stop": ["x"],
            "service_tier": "flex",
            "modalities": ["text"],
            "prediction": {"type": "content", "content": "a"},
        },
    ),
    "another model": ([user("hi")], {"model": "other"}),
    "an empty model": ([user("hi")], {"model": ""}),
    "options that are null": ([user("hi")], {"temperature": None, "tools": None, "tool_choice": None}),
    "a tool": ([user("hi")], {"tools": [tool()], "tool_choice": "auto"}),
    "a choice without tools": ([user("hi")], {"tool_choice": "auto"}),
    "an empty list of tools": ([user("hi")], {"tools": [], "tool_choice": "required"}),
    "a tool and more calls": ([user("hi")], {"tools": [tool()], "allow_multiple_tool_calls": False}),
    "a text as the form": ([user("hi")], {"response_format": {"type": "text"}}),
    "a form with a schema beside the type": (
        [user("hi")],
        {"response_format": {"type": "json_schema", "schema": {"type": "object"}}},
    ),
    "a schema with other fields": (
        [user("hi")],
        {"response_format": {"type": "object", "additionalProperties": True, "title": "A b!"}},
    ),
    "a schema with a description": (
        [user("hi")],
        {"response_format": {"properties": {"a": {"type": "object", "properties": {}}}, "description": "d"}},
    ),
    "a schema with parts": ([user("hi")], {"response_format": {"anyOf": [{"type": "string"}]}}),
    "an empty form": ([user("hi")], {"response_format": {}}),
    "another form": ([user("hi")], {"response_format": {"type": "grammar"}}),
    "a conversation": ([user("hi")], {"conversation_id": "c"}),
    "no messages": ([], {}),
}


def whole(message, reason="stop", **more):
    choice = {"index": 0, "message": {"role": "assistant", "content": None, **message}, "finish_reason": reason}
    return answer([choice], **more)


def answer(choices, **more):
    return {
        "id": "a1",
        "object": "chat.completion",
        "created": 1_700_000_000,
        "model": "m",
        "choices": choices,
        **more,
    }


def wanted(index=0, call_id="c1", name="f", arguments="{}", **more):
    call = {"index": index, "id": call_id, "type": "function", "function": {"name": name, "arguments": arguments}}
    return {**call, **more}


def once(call):
    return {key: value for key, value in call.items() if key != "index"}


USAGE = {
    "prompt_tokens": 5,
    "completion_tokens": 3,
    "total_tokens": 8,
    "prompt_tokens_details": {"cached_tokens": 2, "audio_tokens": 0},
    "completion_tokens_details": {"reasoning_tokens": 1},
}
CUSTOM = {"id": "c2", "type": "custom", "custom": {"name": "g", "input": "x"}}

ANSWERS = {
    "a text": whole({"content": "hi"}),
    "an empty text": whole({"content": ""}),
    "nothing": whole({}),
    "a call": whole({"tool_calls": [once(wanted())]}, "tool_calls"),
    "a text and two calls": whole({"content": "a", "tool_calls": [once(wanted()), once(wanted(0, "c2", "g", ""))]}),
    "a tool of another kind": whole({"content": "a", "tool_calls": [CUSTOM]}),
    "a refusal": whole({"refusal": "no"}),
    "a text and a refusal": whole({"content": "a", "refusal": "no"}),
    "details": whole({"content": "a", "reasoning_details": [{"text": "é"}]}),
    "empty details": whole({"content": "a", "reasoning_details": []}),
    "a text, a call and details": whole({"content": "a", "tool_calls": [once(wanted())], "reasoning_details": [1]}),
    "the counts": whole({"content": "a"}, usage=USAGE),
    "a fingerprint": whole({"content": "a"}, system_fingerprint="fp"),
    "the end by length": whole({"content": "a"}, "length"),
    "two choices": answer([
        {"index": 0, "message": {"role": "assistant", "content": "a"}, "finish_reason": "length"},
        {"index": 1, "message": {"role": "assistant", "content": "b"}, "finish_reason": "stop"},
    ]),
}


def piece(delta, reason=None, index=0, **more):
    choice = {"index": index, "delta": delta, "finish_reason": reason}
    return {**answer([choice], **more), "object": "chat.completion.chunk"}


def last(**more):
    return {**answer([], **more), "object": "chat.completion.chunk"}


def next_part(index=0, arguments=""):
    return {"index": index, "function": {"arguments": arguments}}


STREAMS = {
    "a text": [piece({"role": "assistant", "content": ""}), piece({"content": "a"}), piece({"content": "b"}, "stop")],
    "a text and the counts": [piece({"content": "a"}, "stop"), last(usage=USAGE)],
    "counts in each piece": [
        piece({"content": "a"}, usage={"prompt_tokens": 5, "completion_tokens": 1, "total_tokens": 6}),
        piece({"content": "b"}, "stop", usage=USAGE),
    ],
    "a call": [
        piece({"tool_calls": [wanted(arguments="")]}),
        piece({"tool_calls": [next_part(arguments='{"a":')]}),
        piece({"tool_calls": [next_part(arguments="1}")]}),
        piece({}, "tool_calls"),
    ],
    "two calls in turns": [
        piece({"tool_calls": [wanted(arguments='{"a"')]}),
        piece({"tool_calls": [wanted(1, "c2", "g", '{"b"')]}),
        piece({"tool_calls": [next_part(0, ":1}"), next_part(1, ":2}")]}),
        piece({}, "tool_calls"),
    ],
    "a text and a call": [
        piece({"content": "a"}),
        piece({"tool_calls": [wanted()]}),
        piece({"content": "b"}),
        piece({}, "tool_calls"),
    ],
    "a refusal": [piece({"refusal": "n"}), piece({"refusal": "o"}, "stop")],
    "a text and a refusal": [piece({"content": "a"}), piece({"refusal": "no"}, "stop")],
    "details": [piece({"content": "a", "reasoning_details": [1]}), piece({}, "stop")],
    "a fingerprint": [piece({"content": "a"}, system_fingerprint="fp"), piece({}, "stop", system_fingerprint="fp")],
}


def read(value):
    more = {key: item for key, item in value.items() if key not in ("role", "contents")}
    return Message(value["role"], [Content.from_dict(part) for part in value["contents"]], **more)


def shown(response):
    messages = []
    for message in response.messages:
        contents = []
        for content in message.contents:
            fields = content.to_dict(exclude={"raw_representation"})
            # The id of the framework is new each time.
            if fields["type"] == "function_call":
                fields.pop("id", None)
            contents.append(fields)
        messages.append({"role": message.role, "message_id": message.message_id, "contents": contents})
    return {
        "messages": messages,
        "response_id": response.response_id,
        "created_at": response.created_at,
        "model": response.model,
        "finish_reason": response.finish_reason,
        "usage": response.usage_details,
        "properties": response.additional_properties,
    }


def request(client, messages, options):
    copy = json.loads(json.dumps({"messages": messages, "options": options}))
    try:
        body = client._prepare_options([read(m) for m in copy["messages"]], copy["options"])
        return {"body": body}
    except Exception as error:
        return {"error": str(error)}


class Stream:
    def __init__(self, chunks):
        self.chunks = chunks

    async def __aenter__(self):
        return self

    async def __aexit__(self, *_):
        pass

    async def __aiter__(self):
        for chunk in self.chunks:
            yield ChatCompletionChunk.model_validate(chunk)


async def streamed(client, chunks):
    async def create(**_):
        return Stream(chunks)

    with patch.object(client.client.chat.completions, "create", side_effect=create):
        return await client.get_response([Message("user", ["hi"])], stream=True).get_final_response()


async def main():
    client = OpenAIChatCompletionClient(model="test-model", api_key="test-key")
    out = {"requests": [], "answers": [], "streams": []}
    for why, (messages, options) in REQUESTS.items():
        case = {"why": why, "messages": messages, "options": options}
        out["requests"].append({**case, **request(client, messages, options)})
    for why, body in ANSWERS.items():
        answer = client._parse_response_from_openai(ChatCompletion.model_validate(body), {})
        out["answers"].append({"why": why, "body": body, "answer": shown(answer)})
    for why, chunks in STREAMS.items():
        out["streams"].append({"why": why, "chunks": chunks, "answer": shown(await streamed(client, chunks))})
    path = Path(__file__).with_suffix(".json")
    path.write_text(json.dumps(out, indent=1, ensure_ascii=False) + "\n")


asyncio.run(main())
