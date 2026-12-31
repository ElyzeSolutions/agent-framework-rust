# /// script
# requires-python = "==3.13.*"
# dependencies = ["agent-framework-core==1.29.0"]
# ///
"""Writes `reference.json`: random conversations and unusual ids, and what Agent Framework for Python makes of them.

Run it after a change of the cases: `uv run --script reference.py`. The tests in `reference.rs` read the file.
"""

import asyncio
import json
import random
import tempfile
from pathlib import Path

from agent_framework import AgentSession, Content, FileHistoryProvider, FileSessionStore, Message
from agent_framework._filesystem import _storage_key_segment
from agent_framework._sessions import _filter_approval_control_messages, filter_new_messages

rng = random.Random(1)


def messages(parts):
    return [Message(role, [text], message_id=id) for role, text, id in parts]


def message():
    role = rng.choice(["user", "assistant"])
    return [role, rng.choice("ab"), rng.choice([None] * 6 + ["1", "2"])]


def overlap():
    """Often the new messages repeat the end of the stored ones, or all of them after some context."""
    stored = [message() for _ in range(rng.randrange(7))]
    more = [message() for _ in range(rng.randrange(4))]
    match rng.randrange(4):
        case 0:
            new = more
        case 1:
            new = stored[rng.randrange(len(stored) + 1) :] + more
        case 2:
            new = [message() for _ in range(rng.randrange(3))] + stored + more
        case _:
            new = [message() for _ in range(rng.randrange(7))]
    left = filter_new_messages(messages(stored), messages(new))
    return [stored, new, len(left)]


def content(part):
    """A part is its kind, the id of the question, the `call_id`, the id of the framework, and two facts."""
    kind, request, call_id, id, hosted, replaces = part
    if kind == "text":
        return Content.from_text("t")
    if kind == "result":
        return Content.from_function_result(call_id=call_id, result="done")
    properties = {"server_label": "s"} if hosted else None
    call = Content.from_function_call(
        call_id=call_id, name="f", arguments="{}", id=id, additional_properties=properties
    )
    if kind == "call":
        return call
    if kind == "ask":
        properties = {"_replacement_approval_request": True} if replaces else None
        return Content.from_function_approval_request(id=request, function_call=call, additional_properties=properties)
    return Content.from_function_approval_response(approved=True, id=request, function_call=call)


def approvals():
    """The ids are few, so questions, decisions and results meet often, also in a wrong order."""
    kinds = ["ask"] * 3 + ["decide"] * 3 + ["result"] * 2 + ["call", "text"]
    case = []
    for _ in range(rng.randrange(1, 9)):
        case.append([
            [
                rng.choice(kinds),
                rng.choice("pqr"),
                rng.choice("xy"),
                rng.choice([None, "p", "o"]),
                rng.random() < 0.15,
                rng.random() < 0.3,
            ]
            for _ in range(rng.randrange(4))
        ])
    built = [Message("assistant", [content(part) for part in parts]) for parts in case]
    places = {id(part): [m, p] for m, one in enumerate(built) for p, part in enumerate(one.contents)}
    left = _filter_approval_control_messages(built)
    return [case, [[places[id(part)] for part in one.contents] for one in left]]


IDS = [
    "a", "A", "", ".", "..", "a.", ".a", "a.b", "a..b", "~a", "con", "con.txt", "com1", "com0", "com10", "com\u00b9", "lpt9.a.b",
    "prn", "aux.", "nul", "conx", "clock$", "../chat", "a/b", "a\\b", "a b", "\u00e9", "e\u0301", "\u65e5\u672c", "\0", "\n",
    "ab", "abc", "abcd", "abcde", "abcdeF", "1", "12", "1234567890", "-", "_", "--", "x" * 180, "x" * 181, "X" * 106, "X" * 107,
    "X" * 128, "\U0001f600" * 30, "tenant:user:0198F0C5",
]


async def files():
    """The files of a session and its history, as Python writes them."""
    with tempfile.TemporaryDirectory() as folder:
        parts = [
            Message("user", ["H\u00e9llo\n\"you\" \U0001f600"]),
            Message("assistant", [content(["call", "p", "x", "o", False, False]), "t"], message_id="m1"),
            Message("tool", [content(["result", "p", "x", None, False, False])]),
        ]
        session = AgentSession(session_id="s1", service_session_id={"response_id": "r"})
        session.state["in_memory"] = {"messages": parts}
        session.state["mine"] = {"count": 3}
        await FileHistoryProvider(folder).save_messages("s1", parts)
        await FileSessionStore(folder).set("s1", session)
        return {name: (Path(folder) / name).read_text("utf-8") for name in ("s1.jsonl", "s1.json")}


def lines(cases):
    return "[\n" + ",\n".join(json.dumps(case, separators=(",", ":")) for case in cases) + "\n]"


found = {
    "overlap": [overlap() for _ in range(400)],
    "approvals": [approvals() for _ in range(300)],
    "names": [[id, _storage_key_segment(id, encoded_prefix="~session-")] for id in IDS],
}
parts = [f'"{name}": {lines(cases)}' for name, cases in found.items()]
parts.append(f'"files": {json.dumps(asyncio.run(files()))}')
Path(__file__).with_name("reference.json").write_text("{\n" + ",\n".join(parts) + "\n}\n")
