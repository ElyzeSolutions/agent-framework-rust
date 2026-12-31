# /// script
# requires-python = ">=3.13"
# dependencies = ["agent-framework-core==1.29.0", "agent-framework-openai==1.19.1"]
# ///
"""Writes `python_requests.json`: unusual messages and options, and what the Python version makes of them.

Run it with `uv run crates/openai/tests/own/python_requests.py`. It sends nothing.
"""

import asyncio
import json
from pathlib import Path

from agent_framework import Content, Message
from agent_framework.openai import OpenAIChatClient

STORED = {"previous_response_id": "resp_1"}


def text(value, **more):
    return {"type": "text", "text": value, **more}


def props(**properties):
    return {"additional_properties": properties}


def openai(**properties):
    return props(openai=properties)


def user(*contents, **more):
    return {"role": "user", "contents": [text(c) if isinstance(c, str) else c for c in contents], **more}


def assistant(*contents, **more):
    return {**user(*contents, **more), "role": "assistant"}


def tool(*contents, **more):
    return {**user(*contents, **more), "role": "tool"}


def call(call_id="call_1", name="f", arguments="{}", **more):
    return {"type": "function_call", "call_id": call_id, "name": name, "arguments": arguments, "hosted": False, **more}


def result(call_id="call_1", value="ok", **more):
    items = [text(value)] if isinstance(value, str) else None
    return {"type": "function_result", "call_id": call_id, "result": value, "items": items, **more}


def thought(item_id="rs_1", value="thinking", **more):
    return {"type": "text_reasoning", "id": item_id, "text": value, **more}


def secret(item_id="rs_1", value="thinking", **more):
    return thought(item_id, value, protected_data="secret", **more)


def uri(value, media_type, **more):
    return {"type": "uri", "uri": value, "media_type": media_type, **more}


def data(media_type, **more):
    return {"type": "data", "uri": f"data:{media_type};base64,AAAA", "media_type": media_type, **more}


def mcp(call_id="mcp_1", arguments="{}", **more):
    call = {"type": "mcp_server_tool_call", "call_id": call_id, "tool_name": "find", "server_name": "docs"}
    return {**call, "arguments": arguments, **more}


def mcp_result(output, call_id="mcp_1"):
    return {"type": "mcp_server_tool_result", "call_id": call_id, "output": output}


def search(tool_name="web_search", call_id="s_1", arguments=None, **more):
    return {"type": "search_tool_call", "call_id": call_id, "tool_name": tool_name, "arguments": arguments, **more}


def found(tool_name="web_search", call_id="s_1", value=None, **more):
    return {"type": "search_tool_result", "call_id": call_id, "tool_name": tool_name, "result": value, **more}


def shell(call_id="sh_1", raw=None):
    return {"type": "shell_tool_call", "call_id": call_id, "commands": ["ls"], "$raw": raw}


def cite(**note):
    return text("answer", annotations=[{"type": "citation", **note}])


IMAGE = uri("https://x.test/a.png", "image/png")
MARK = {"prompt_cache_breakpoint": {"mode": "explicit"}}
OPEN_PAGE = {"type": "open_page", "url": "https://x.test"}
SPAN = {"type": "text_span", "start_index": 0, "end_index": 6}
SHELL_ITEM = {
    "type": "shell_call",
    "id": "item_1",
    "call_id": "sh_1",
    "status": "completed",
    "action": {"commands": ["ls"]},
}
COMPUTER = {"type": "computer_tool_call", "id": "cu_1", "call_id": "call_1", "actions": [{"type": "wait"}]}
SCREEN = {"type": "computer_tool_result", "call_id": "call_1", "screenshot": IMAGE}
REMOTE = openai(shell_output_type="shell_call_output")
LOCAL = openai(shell_output_type="local_shell_call_output", local_shell_call_item_id="lsh_1")

CASES = {
    # Order and roles
    "text goes behind the calls of its message": ([assistant("one", call(), "two"), tool(result())], {}),
    "a system message stays a message": ([{"role": "system", "contents": [text("rules")]}, user("hi")], {}),
    "a developer message with an image": ([{"role": "developer", "contents": [text("look"), IMAGE]}], {}),
    "a tool message with a text": ([tool(result(), "note")], {}),
    "an empty text": ([user("")], {}),
    "a message without contents": ([user(), user("hi")], {}),
    "a search between two texts": ([assistant("a", search(arguments=OPEN_PAGE), "b")], {}),
    "a computer call between two texts": ([assistant("a", COMPUTER, "b"), tool("c", SCREEN, "d")], {}),
    # Calls
    "a call id with the prefix of an item": ([assistant(call("fc_1")), tool(result("fc_1"))], {}),
    "a call with an item id without its prefix": ([assistant(call(**openai(item_id="own")))], {}),
    "the new place of an item id wins": ([assistant(call(**props(openai={"item_id": "fc_new"}, fc_id="fc_old")))], {}),
    "a null in the new place hides the old one": ([assistant(call(**props(openai={"item_id": None}, fc_id="fc_old")))], {}),
    "a call with a status": ([assistant(call(status="completed"))], {}),
    "an old status in the properties": ([assistant(call(**props(status="incomplete")))], {}),
    "two calls with the same id": ([assistant(call(), call()), tool(result(), result())], {}),
    "a call without an id": ([assistant(call(""), "text"), user("hi")], {}),
    "a result without a call": ([tool(result("call_9"))], {}),
    "a result without an id": ([tool(result(""))], {}),
    # Results
    "a result with an image": ([tool(result(value="text", items=[text("text"), IMAGE]))], {}),
    "a result with marks for the cache": (
        [tool(result(value="text", items=[text("text", **props(**MARK)), {**IMAGE, **props(**MARK)}]))],
        {},
    ),
    "a result with a content that has no form": (
        [tool(result(value="text", items=[IMAGE, {"type": "error", "message": "x"}, data("audio/ogg")]))],
        {},
    ),
    "a result with only a content that has no form": ([tool(result(value="", items=[data("audio/ogg")]))], {}),
    "a result with an exception": ([tool(result(value="Error: failed", exception="private"))], {}),
    "a result with a null": ([tool(result(value=None))], {}),
    "a result with letters of another language": ([tool(result(value={"a": "Zürich", "b": [1, 2.5, None]}))], {}),
    "a result with a list": ([tool(result(value=[{"type": "input_text", "text": "a"}]))], {}),
    # Reasoning
    "reasoning alone without encryption": ([assistant(thought(), "answer")], {}),
    "reasoning alone with encryption": ([assistant(secret(), "answer")], {}),
    "reasoning without an id": ([assistant(thought(None), "answer")], {}),
    "reasoning without an id before a call": ([assistant(thought(None), call())], {}),
    "reasoning in two parts": ([assistant(secret(value="one"), thought(value="two"), call())], {}),
    "reasoning in two messages": ([assistant(secret(value="one")), assistant(thought(value="two"), call())], {}),
    "encryption only in the second part": ([assistant(thought(value="one"), secret(value="two"), call())], {}),
    "reasoning without a text": ([assistant(secret(value=""), call())], {}),
    "a reasoning text and no summary": ([assistant(secret(**props(reasoning_text=True)))], {}),
    "a reasoning text and a summary": ([assistant(secret(**openai(reasoning_text="long")))], {}),
    "the old place of the encryption": ([assistant(thought(**props(encrypted_content="old")), call())], {}),
    "a user message between reasoning and call": ([assistant(thought()), user("hi"), assistant(call())], {}),
    "only the result follows from reasoning": ([assistant(thought(), call()), tool(result()), user("hi")], {}),
    "reasoning before a hosted shell call": ([assistant(thought(), shell(raw=SHELL_ITEM))], {}),
    "reasoning before a computer call": ([assistant(thought(), COMPUTER), tool(SCREEN)], {}),
    "two broken groups in one error": (
        [assistant(thought("rs_1"), call("a")), user("hi"), assistant(thought("rs_2"), call("b"), call("c"))],
        {},
    ),
    "a broken group in a stored conversation": ([assistant(thought(), call()), tool(result())], STORED),
    # MCP
    "a remote call with an object": ([assistant(mcp(arguments={"q": "ü", "n": 1}))], {}),
    "a remote call without arguments": ([assistant(mcp(arguments=None))], {}),
    "a remote result as a text": ([assistant(mcp(), mcp_result("done"))], {}),
    "a remote result as a null": ([assistant(mcp(), mcp_result(None))], {}),
    "a remote result as an object": ([assistant(mcp(), mcp_result({"b": 1, "a": "ü"}))], {}),
    "a remote result as a list": ([assistant(mcp(), mcp_result(["a", {"text": "b"}, {"c": 1}, 2]))], {}),
    "a second remote result": ([assistant(mcp(), mcp_result("one"), mcp_result("two"))], {}),
    "a remote result before its call": ([assistant(mcp_result("done"), mcp())], {}),
    "a question about a hosted tool without arguments": (
        [
            assistant({
                "type": "function_approval_request",
                "id": "ap_1",
                "function_call": call(arguments=None, hosted=True, server_name="docs"),
            })
        ],
        {},
    ),
    # Searches
    "a file search in progress": ([assistant(search("file_search", arguments={"queries": ["a"]}))], {}),
    "a file search with results only in its result": (
        [assistant(found("file_search", value={"queries": ["a"], "results": [{"text": "b"}]}))],
        {},
    ),
    "a web search with a status": ([assistant(search(arguments=OPEN_PAGE, status="failed"))], {}),
    "a web search with an unknown status": ([assistant(search(arguments=OPEN_PAGE, status="odd"))], {}),
    "a web search with a wrong status and no action": ([assistant(search(arguments={}, status="odd"))], {}),
    "a search in a page without its pattern": ([assistant(search(arguments={"type": "find_in_page"}), "b")], {}),
    "a result of a search before its call": (
        [assistant(found(value={"action": OPEN_PAGE}), search(arguments=OPEN_PAGE))],
        {},
    ),
    "two results of one search": ([assistant(*[found(value={"action": OPEN_PAGE})] * 2)], {}),
    "a search without an id": ([assistant(search(call_id="", arguments=OPEN_PAGE))], {}),
    "a search of another tool": ([assistant(search("own_search", arguments={}), "b")], {}),
    "a file search with a wrong list": ([assistant(search("file_search", arguments={"queries": "a"}))], {}),
    # Shell
    "a hosted shell call as it came": ([assistant(shell(raw=SHELL_ITEM))], {}),
    "a hosted shell call without an id": ([assistant(shell(raw={**SHELL_ITEM, "id": None}))], {}),
    "a hosted shell call in a stored conversation": ([assistant(shell()), user("hi")], STORED),
    "an empty shell result": ([assistant({"type": "shell_tool_result", "call_id": "sh_1", "outputs": []})], {}),
    "a shell result with a limit": (
        [assistant({"type": "shell_tool_result", "call_id": "sh_1", "outputs": [], "max_output_length": 10})],
        {},
    ),
    "a local shell result in a stored conversation": (
        [
            tool({
                "type": "shell_tool_result",
                "call_id": "sh_1",
                "outputs": [],
                **props(**{"agent_framework.local_tool_result": True}),
            })
        ],
        STORED,
    ),
    "a local result for the hosted form": ([tool(result(value="text", **REMOTE))], {}),
    "a local result with an object": ([tool(result(value={"stdout": "a", "exit_code": "3"}, **REMOTE))], {}),
    "a local result with a ready output": ([tool(result(value={"output": [{"stdout": "a"}]}, **REMOTE))], {}),
    "a local result that ran too long": ([tool(result(value={"stdout": "a", "timed_out": True}, **REMOTE))], {}),
    "a failed local result for the old form": ([tool(result(value="text", exception="private", **LOCAL))], {}),
    "an old form without an item id": (
        [tool(result(**openai(shell_output_type="local_shell_call_output")))],
        {},
    ),
    # Computer
    "a computer result with its fields": (
        [
            assistant({**COMPUTER, "status": "completed"}),
            tool({**SCREEN, "id": "out_1", "status": "completed", "screenshot": {**IMAGE, **props(detail="low")}}),
        ],
        {},
    ),
    "a computer result with a hosted file": (
        [tool({**SCREEN, "screenshot": {"type": "hosted_file", "file_id": "file_1"}})],
        STORED,
    ),
    # Files
    "a file at an address": ([user(uri("https://x.test/a.pdf", "application/pdf"))], {}),
    "a wanted file at an address": (
        [user(uri("https://x.test/a.txt", "text/plain", **openai(content_type="input_file")))],
        {},
    ),
    "a file with a name": ([user(data("application/pdf", **props(filename="a.pdf")))], {}),
    "an image with a new detail": ([user({**IMAGE, **openai(image_detail="low")})], {}),
    "an image with a detail of null": ([user({**IMAGE, **props(detail=None)})], {}),
    "a hosted file with an image type": (
        [user({"type": "hosted_file", "file_id": "file_1", "media_type": "image/png"})],
        {},
    ),
    "an image of the assistant": ([assistant(IMAGE)], {}),
    "a sound with a mark for the cache": ([user(data("audio/wav", **props(**MARK)))], {}),
    "a mark for the cache that is not an object": ([user(text("a", **props(prompt_cache_breakpoint="x")))], {}),
    "a mark for the cache in the new place": ([user(text("a", **props(core=MARK)))], {}),
    # Citations
    "a citation of a page without a title": ([assistant(cite(url="https://x.test", annotated_regions=[SPAN]))], {}),
    "a citation of a page without a region": ([assistant(cite(url="https://x.test", title="a"))], {}),
    "a citation without a source": ([assistant(cite(title="a", annotated_regions=[SPAN]))], {}),
    "a citation of a file without an index": ([assistant(cite(file_id="f", url="a.md"))], {}),
    # Options
    "all renamed options": (
        [user("hi")],
        {"max_tokens": 5, "allow_multiple_tool_calls": True, "tools": [{"type": "web_search"}], "verbosity": "low"},
    ),
    "options that this service does not have": (
        [user("hi")],
        {"seed": 1, "stop": ["a"], "frequency_penalty": 0.5, "presence_penalty": 0.5, "logit_bias": {"1": 1.0}},
    ),
    "options with a null": ([user("hi")], {"temperature": None, "reasoning": None, "store": None}),
    "options that nobody knows": ([user("hi")], {"prompt_cache_key": "a", "future": {"a": [1]}}),
    "a choice without tools": ([user("hi")], {"tool_choice": "required", "allow_multiple_tool_calls": False}),
    "an id of an answer": ([user("hi")], {"conversation_id": "resp_9"}),
    "an id of a conversation": ([user("hi")], {"conversation_id": "conv_9"}),
    "an id of another form": ([user("hi")], {"conversation_id": "thread_9"}),
    "own verbosity and a format": (
        [user("hi")],
        {"text": {"verbosity": "high"}, "response_format": {"type": "json_object"}},
    ),
    "two verbosities": ([user("hi")], {"text": {"verbosity": "high"}, "verbosity": "low"}),
    "the same format two times": (
        [user("hi")],
        {"text": {"format": {"type": "json_object"}}, "response_format": {"type": "json_object"}},
    ),
    "a text that is not an object": ([user("hi")], {"text": "a"}),
    "a schema with a name and without strict": (
        [user("hi")],
        {"response_format": {"type": "json_schema", "name": "a", "schema": {"type": "object"}}},
    ),
    "a schema of another kind": ([user("hi")], {"response_format": {"$ref": "#/$defs/a", "$defs": {"a": {}}}}),
    # Odd values
    "two remote calls with the same id": ([assistant(mcp(), mcp(), mcp_result("one"))], {}),
    "a remote call without an id": ([assistant(mcp(""), mcp_result("one", ""), "a")], {}),
    "a remote result in a later message": ([assistant(mcp()), user("x"), tool(mcp_result("done"))], {}),
    "a remote result of false": ([assistant(mcp(), mcp_result(False))], {}),
    "a file of data at an address": ([user(uri("https://x.test/a.json", "application/json"))], {}),
    "a result with an empty list": ([tool(result(value=[]))], {}),
    "a result with special letters": ([tool(result(value={"a": "😀\u2028\u007f\u0001/\"\\"}))], {}),
    "a result with large and small numbers": ([tool(result(value={"a": 1e16, "b": 1e-7, "c": 1.0, "d": -0.0}))], {}),
    "a local result with a wrong code": ([tool(result(value={"stdout": "a", "exit_code": "x"}, **REMOTE))], {}),
    "a local result with a fraction as code": ([tool(result(value={"stdout": "a", "exit_code": 3.7}, **REMOTE))], {}),
    "a local result with an output of texts": ([tool(result(value={"output": ["a"]}, **REMOTE))], {}),
    "a local result of nothing": ([tool(result(value=None, **LOCAL))], {}),
    "a region that ends before it starts": (
        [assistant(cite(url="https://x.test", annotated_regions=[{**SPAN, "start_index": 6, "end_index": 1}]))],
        {},
    ),
    "a region without an end": (
        [assistant(cite(url="https://x.test", annotated_regions=[{"type": "text_span", "start_index": 1}, SPAN]))],
        {},
    ),
    "a citation of a file in a container": (
        [assistant(cite(file_id="f", url="a.md", annotated_regions=[SPAN], **props(container_id="c")))],
        {},
    ),
    "a call without arguments": ([assistant(call(arguments="")), tool(result())], {}),
    "a call with broken arguments": ([assistant(call(arguments="{a")), tool(result())], {}),
    "a call id with special letters": ([assistant(call("call 1/ü")), tool(result("call 1/ü"))], {}),
    "a question about a local tool": (
        [assistant({"type": "function_approval_request", "id": "ap_1", "function_call": call()}), user("x")],
        {},
    ),
    "the raw item of another shell call": ([assistant(shell(raw={**SHELL_ITEM, "call_id": "other"}))], {}),
    "a computer result without a picture": ([tool({"type": "computer_tool_result", "call_id": "call_1"})], {}),
    "a store in a user message": ([user({"type": "hosted_vector_store", "vector_store_id": "v"}, "x")], {}),
    "the same reasoning in two groups": (
        [assistant(secret(), call("a")), tool(result("a")), user("x"), assistant(secret(), call("b"))],
        {},
    ),
    "one of two reasoning items is encrypted": ([assistant(secret("rs_1"), thought("rs_2"), call())], {}),
    "reasoning before a search that cannot go back": ([assistant(thought(), search(arguments={}), "a")], {}),
    "reasoning before a remote call": ([assistant(thought(), mcp())], {}),
    "the same search two times": ([assistant(search(arguments=OPEN_PAGE), search(arguments=OPEN_PAGE))], {}),
    "the same id for two kinds of search": (
        [assistant(search(arguments=OPEN_PAGE), search("file_search", arguments={"queries": ["a"]}))],
        {},
    ),
    "a file search with broken arguments": ([assistant(search("file_search", arguments='{"queries"'))], {}),
    "a file search with a result of null": (
        [
            assistant(
                search("file_search", arguments={"queries": ["a"]}), found("file_search", value={"results": None})
            )
        ],
        {},
    ),
    "a web search with broken arguments": ([assistant(search(arguments='{"type"'), "b")], {}),
    "an image type in large letters": ([user(uri("https://x.test/a", "IMAGE/PNG"))], {}),
    "a sound with a codec": ([user(data("audio/wav;codecs=1"))], {}),
    "a video": ([user(data("video/mp4"), "x")], {}),
    "a conversation as an object": ([user("hi")], {"conversation": {"id": "conv_1"}}),
    "a conversation without an id": ([user("hi")], {"conversation": {"id": ""}}),
    "an empty id of a conversation": ([user("hi")], {"conversation_id": ""}),
    "two ids of answers": ([user("hi")], {"conversation_id": "resp_2", "previous_response_id": "resp_1"}),
    "a conversation without a store": (
        [assistant(call()), tool(result())],
        {"store": False, "conversation_id": "resp_1"},
    ),
    "two different formats": (
        [user("hi")],
        {"text": {"format": {"type": "text"}}, "response_format": {"type": "json_object"}},
    ),
    "a format without a schema": ([user("hi")], {"response_format": {"type": "json_schema", "json_schema": {}}}),
    "an empty format": ([user("hi")], {"response_format": {}}),
    "a schema with other fields": (
        [user("hi")],
        {"response_format": {"type": "object", "additionalProperties": True, "title": "A b!"}},
    ),
    "no messages": ([], {}),
    "only messages that are not sent": ([assistant({"type": "error", "message": "x"})], {}),
}


def message(value):
    contents = []
    for part in value["contents"]:
        raw = part.pop("$raw", None)
        content = Content.from_dict(part)
        content.raw_representation = raw
        contents.append(content)
    more = {key: item for key, item in value.items() if key not in ("role", "contents")}
    return Message(value["role"], contents, **more)


async def main():
    client = OpenAIChatClient(model="test-model", api_key="test-key")
    out = []
    for why, (messages, options) in CASES.items():
        case = json.loads(json.dumps({"why": why, "messages": messages, "options": options}))
        copy = json.loads(json.dumps(case))
        try:
            body = await client._prepare_options([message(m) for m in copy["messages"]], copy["options"])
            case["body"] = json.loads(json.dumps(body))
        except Exception as error:
            case["error"] = str(error)
        out.append(case)
    path = Path(__file__).with_suffix(".json")
    path.write_text(json.dumps(out, indent=1, ensure_ascii=False) + "\n")


asyncio.run(main())
