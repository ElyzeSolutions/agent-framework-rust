# /// script
# requires-python = "==3.13.*"
# dependencies = ["agent-framework-core==1.29.0"]
# ///
"""Writes `reference.json`: unusual inputs, and what Agent Framework for Python makes of them.

Run it after a change of the cases: `uv run --script reference.py`. The tests in `reference.rs` read the file.
"""

import json
import logging
from pathlib import Path

from agent_framework import AgentResponse, AgentResponseUpdate, ChatResponse, ChatResponseUpdate, Content, Message
from agent_framework._types import _CumulativeUsageProjector, prepend_instructions_to_messages

logging.disable()


def stream(case):
    agent = case.get("agent", False)
    update_type, response_type = (AgentResponseUpdate, AgentResponse) if agent else (ChatResponseUpdate, ChatResponse)
    response = response_type.from_updates(
        [update_type.from_dict(update) for update in case["updates"]], output_format_type={"type": "object"}
    )
    found = {
        "response": response.to_dict(),
        "properties": response.additional_properties,
        "text": response.text,
        "unmeasured": sorted(response._unmeasured_usage_counts),
        "state": response._operation_state,
        "updates": [update.to_dict() for update in response.to_updates()],
    }
    try:
        found["value"] = response.value
    except ValueError:
        found["value"] = "not JSON"
    # A usage count that nobody measured comes back as 0. All else stays, so the file has only the answers that change.
    again = response_type.from_updates(response.to_updates()).to_dict()
    found["again"] = again if again != found["response"] else None
    return found


def join(case):
    first, *later = [Content.from_dict(part) for part in case["parts"]]
    for part in later:
        first = first + part
    return first.to_dict()


def project(case):
    projector = _CumulativeUsageProjector()
    seen = []
    for contents in case["project"]:
        if contents is None:
            projector.complete_inner_stream()
        else:
            seen.append(projector.project(ChatResponseUpdate.from_dict({"contents": contents})).to_dict()["contents"])
    return seen


def prepend(case):
    messages = [Message.from_dict(message) for message in case["messages"]]
    done = prepend_instructions_to_messages(messages, case["instructions"])
    return [message.to_dict() for message in done]


def run(case):
    act = next(act for key, act in ACTS.items() if key in case)
    try:
        return act(case)
    except Exception as error:
        return {"error": type(error).__name__}


ACTS = {"updates": stream, "parts": join, "project": project, "messages": prepend}


def text(text, **more):
    return {"type": "text", "text": text, **more}


def thought(text=None, **more):
    return {"type": "text_reasoning", "text": text, **more}


def call(call_id, arguments, name="f", **more):
    return {"type": "function_call", "call_id": call_id, "name": name, "arguments": arguments, **more}


def code(call_id, inputs, **more):
    return {"type": "code_interpreter_tool_call", "call_id": call_id, "inputs": inputs, **more}


def output(call_id, outputs, **more):
    return {"type": "code_interpreter_tool_result", "call_id": call_id, "outputs": outputs, **more}


def usage(mode=None, **counts):
    return {"type": "usage", "usage_details": counts, "merge_mode": mode}


def part(key, **more):
    return {"additional_properties": {"core": {"stream_part_id": key}, **more}}


def props(**more):
    return {"additional_properties": more}


def each(*contents):
    return [{"contents": [content]} for content in contents]


IMAGE = {"type": "uri", "uri": "https://x/a.png", "media_type": "image/png"}
NOTE = {"type": "citation", "annotated_regions": [{"type": "text_span", "start_index": 0, "end_index": 1}]}
REPLACE = {"merge_mode": "replace"}

CASES = {
    # Function calls.
    "three calls in turns with texts between them": {
        "updates": each(
            call("a", "1"), call("b", "2"), text("x"), call("c", "3"), call("a", "4"), text("y"), call("b", "5")
        )
    },
    "a chunk without a call_id after a text is a new call": {
        "updates": each(call("a", "{"), text("x"), call("", "}", name=""))
    },
    "a chunk without a call_id joins the last call and not the one before": {
        "updates": each(call("a", "1"), call("b", "2"), call("a", "3"), call("", "4", name=""))
    },
    "an id comes late over a chunk without a call_id": {
        "updates": each(call("a", "1"), call("", "2", id="i"), call("a", "3"), call("a", "4", id="i"), call("a", "5"))
    },
    "an empty id is an id for a chunk without one": {
        "updates": each(call("a", "1", id=""), call("a", "2"), call("a", "3", id=""), call("a", "4"))
    },
    "an empty id goes away and the call is open again": {
        "updates": each(call("a", "1", id=""), call("", "2"), call("a", "3"))
    },
    "empty ids join over messages": {
        "updates": [
            {"role": "assistant", "contents": [call("a", "1", id="")]},
            {"role": "tool", "contents": [text("r")]},
            {"role": "assistant", "contents": [call("a", "2", id=""), text("s")]},
        ]
    },
    "the same id with two call_ids is an error at the end": {"updates": each(call("a", "1", id="i"), call("b", "2", id="i"))},
    "another server is another call": {
        "updates": each(call("a", "1", server_name="s"), call("a", "2", server_name="t"), call("a", "3"))
    },
    "a replacement of the arguments in the middle": {
        "updates": each(call("a", "1"), call("a", {"b": 2}, name="g", **REPLACE), call("a", {"c": 3}), call("a", None))
    },
    "a replacement without arguments removes them": {"updates": each(call("a", "1"), call("a", None, **REPLACE))},
    "text after an object is an error": {"updates": each(call("a", {"b": 2}), call("a", "x"))},
    "an empty object joins with a text": {"updates": each(call("a", {}), call("a", "{}"), call("a", {}), call("a", " "))},
    "a legacy label makes the whole call hosted": {
        "updates": each(call("a", "1"), call("a", "2", **props(server_label="s")), call("a", "3", hosted=False))
    },
    "status and exception of a call: the last one that is there": {
        "updates": each(
            call("a", "1", status="in_progress", exception="e"), call("a", "2", status="", informational_only=True), call("a", "3")
        )
    },
    # Texts and reasoning.
    "a replacement in the middle of a text": {
        "updates": each(text("a"), text("b", **REPLACE), text("c", merge_mode="append"), text("d"))
    },
    "a replacement does not go back over another content": {"updates": each(text("a"), IMAGE, text("b", **REPLACE))},
    "a replacement after a refusal starts a new text": {
        "updates": each(text("a", **props(model_output_kind="refusal")), text("b", **REPLACE))
    },
    "a kind of output that is null counts as none and hides the old place": {
        "updates": each(
            text("a"), text("b", **props(core={"model_output_kind": None}, model_output_kind="refusal")), text("c")
        )
    },
    "parts in turns with a text without a part between them": {
        "updates": each(text("1", **part("a")), text("2"), text("3", **part("b")), text("4", **part("a")), text("5"), text("6"))
    },
    "a part id that is empty or no text is no part id": {
        "updates": each(text("1", **part("")), text("2", **part(7)), text("3"), text("4", **props(core="x")))
    },
    "a replacement changes only its part, with its notes": {
        "updates": each(
            text("1", annotations=[NOTE], **part("a", p=1)),
            text("2", **part("b")),
            text("3", annotations=[], merge_mode="replace", **part("a", p=2, q=3)),
            text("4", **part("a")),
        )
    },
    "an empty text alone stays": {"updates": each(text(""), IMAGE, text(None))},
    "several signatures before and after the parts of one item": {
        "updates": each(
            thought(id="r", protected_data="0"),
            thought(id="r", status="s"),
            thought("a", id="r", **part("1")),
            thought("b", id="r", **part("2")),
            thought(id="r", protected_data="1"),
            thought("", id="r", protected_data="2"),
            thought("c", id="r", **part("1")),
            thought(id="r", protected_data="3"),
        )
    },
    "a signature of another item starts a reasoning": {
        "updates": each(thought("a", id="r", **part("1")), thought(id="q", protected_data="1"), thought(id="r", protected_data="2"))
    },
    "a signature after a text of the answer is alone": {
        "updates": each(thought("a", id="r", **part("1")), text("x"), thought(id="r", protected_data="1"))
    },
    "an early update without an id does not go to the part": {
        "updates": each(thought(protected_data="0"), thought("a", id="r", **part("1")))
    },
    "a replacement of a whole item is not a signature": {
        "updates": each(thought("a", id="r", **part("1")), thought(id="r", protected_data="1", **REPLACE), thought("b"))
    },
    "a summary and a full text join when one of them has no text yet": {
        "updates": each(
            thought("", **props(openai={"reasoning_text": None})), thought("a"), thought("b", **props(reasoning_text=0)), thought("c")
        )
    },
    "a replacement of a reasoning without a text": {
        "updates": each(thought("a", id="", protected_data="1", status="x"), thought(id="r", **REPLACE), thought(protected_data=""))
    },
    # Code interpreter.
    "code in turns, and the result with the same call_id apart": {
        "updates": each(
            code("a", [text("1")]), output("a", [text("r")]), code("b", [text("2")]), code("a", [text("3")]), output("a", [IMAGE]), output("a", [text("s")])
        )
    },
    "code: null, empty and replaced lists": {
        "updates": each(
            code("a", None), code("a", []), code("a", [text("1"), text("2", **REPLACE)]), code("a", []),
            code("b", [text("1")]), code("b", None, **REPLACE), code("b", None), code("b", [text("2")]),
        )
    },
    "code: the call_id comes after the id of the item, and other values are no id": {
        "updates": each(
            code("", [text("1")], **props(item_id="i")),
            code("i", [text("2")], status="s"),
            code(None, [text("3")], **props(openai={"item_id": None}, item_id="i")),
            code(None, [text("4")], **props(item_id=5)),
        )
    },
    "code: texts and refusals in one list become one text, the last properties win outside": {
        "updates": each(
            code("a", [text("1", **props(k=1))], annotations=[NOTE], **props(k=1, o={"a": 1})),
            code("a", [text("2", **props(k=2, model_output_kind="refusal"))], annotations=[], **props(k=2, o={"b": 1})),
        )
    },
    # Usage.
    "usage: null, a replacement and wrong values": {
        "updates": each(
            usage(a=1, b=None, c=True), usage(a=None, d=2.0), usage("replace", a=5, b=None, e="x"), usage(a=1, b=2), usage(e=3, f=None)
        )
    },
    "usage: an empty replacement removes the counts": {"updates": each(usage(a=1), usage("replace"))},
    "usage makes a message that goes away": {
        "updates": [{"contents": [usage(a=1)], "message_id": "1"}, {"contents": [text("x")], "message_id": "2"}]
    },
    # Messages and answers.
    "a replacement for an older message is a new message": {
        "updates": [
            {"contents": [text("a")], "message_id": "1"},
            {"contents": [text("b")], "message_id": "2"},
            {"contents": [text("c")], "message_id": "1", "merge_mode": "replace"},
        ]
    },
    "empty names and roles never start a message": {
        "agent": True,
        "updates": [
            {"contents": [text("a")], "role": "user", "author_name": "n", "message_id": "1"},
            {"contents": [text("b")], "role": "", "author_name": "", "message_id": ""},
            {"contents": [text("c")], "author_name": "m", "agent_id": ""},
        ],
    },
    "a call does not join over a new message": {
        "updates": [
            {"contents": [call("a", "1")], "role": "assistant"},
            {"contents": [call("a", "2")], "role": "tool"},
            {"contents": [call("a", "3")]},
        ]
    },
    "empty values of the answer: some count and some do not": {
        "updates": [
            {"response_id": "r", "model": "m", "created_at": "t", "conversation_id": "c", "finish_reason": "stop"},
            {"response_id": "", "model": "", "created_at": "", "conversation_id": "", "finish_reason": ""},
            {"additional_properties": {"a": {"b": {"c": 1}}, "d": {"e": 1}}},
            {"additional_properties": {"a": {"b": {"f": 1}}, "d": None}},
        ]
    },
    "a token goes and comes back": {
        "agent": True,
        "updates": [
            {"continuation_token": {"t": 1}, "_operation_state": "in_progress"},
            {"continuation_token": {"t": 2}, "_operation_state": "terminal"},
            {"_operation_state": "in_progress"},
            {"continuation_token": {}},
        ],
    },
    "the value: blank texts are skipped, and a number is a value": {
        "updates": [
            {"contents": [text(" 4"), IMAGE, text("2 ")], "role": "assistant"},
            {"contents": [text("tool")], "role": "tool"},
            {"contents": [text(" \n")], "role": "assistant"},
        ]
    },
    "the value: a refusal without a text stops the search": {
        "updates": [
            {"contents": [text("{}")], "message_id": "1"},
            {"contents": [text("", **props(core={"model_output_kind": "refusal"}))], "message_id": "2"},
        ]
    },
    "no updates": {"updates": []},
    # One content and the next one.
    "join: the id of a reasoning that is null against an empty one": {"parts": [thought("a", id=""), thought(None)]},
    "join: notes that are null against an empty list": {"parts": [text("a"), text("b", annotations=[]), text("c")]},
    "join: a text that asks for an answer": {"parts": [text("a", user_input_request=True), text("b")]},
    "join: a call that asks for an answer": {"parts": [call("a", "1", user_input_request=True), call("a", "2")]},
    "join: code that asks for an answer": {"parts": [code("a", []), code("a", [], user_input_request=True)]},
    "join: properties of the first part win, one level deep": {
        "parts": [text("a", **props(n={"x": {"y": 1}}, f=1)), text("b", **props(n={"x": {"z": 1}, "w": 2}, f={"g": 1}))]
    },
    "join: images never join": {"parts": [IMAGE, IMAGE]},
    # Usage of several streams.
    "project: additions, a snapshot and wrong values in one update": {
        "project": [
            [usage(a=1, x="y"), usage(a=2)], None, None,
            [usage(a=3), text("t"), usage("replace", a=10, b=None), usage(a=1, b=1, c=False)], None,
            [usage("append", b=2, c=4)], [usage("replace")], None, [usage(a=0)],
        ]
    },
    # Instructions.
    "prepend: blank ones do not count for the comparison": {
        "messages": [Message("system", ["a"]).to_dict(), Message("system", ["b"]).to_dict(), Message("user", ["a"]).to_dict()],
        "instructions": ["a", " \n", "b", "c", "a"],
    },
}

if __name__ == "__main__":
    cases = {name: {**case, "python": run(case)} for name, case in CASES.items()}
    lines = [f"{json.dumps(name)}: {json.dumps(case)}" for name, case in cases.items()]
    Path(__file__).with_suffix(".json").write_text("{\n" + ",\n".join(lines) + "\n}\n")
