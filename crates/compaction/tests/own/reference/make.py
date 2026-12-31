"""Writes what Python 1.29.0 does with random conversations.

Run it with the package `agent_framework` 1.29.0: `python make.py python.json 60`. The conversations are the same in each run. They have no
call without a result, because Rust treats these calls in another way on purpose.
"""

import asyncio
import json
import random
import sys

from agent_framework import Content, Message
from agent_framework import _compaction as c
from agent_framework._compaction import (
    CharacterEstimatorTokenizer,
    ContextWindowCompactionStrategy,
    SelectiveToolCallCompactionStrategy,
    SlidingWindowStrategy,
    TokenBudgetComposedStrategy,
    ToolResultCompactionStrategy,
    TruncationStrategy,
)


def build(code, n):
    kind, *ids = code
    mid = f"m{n}"
    if kind == "user":
        m = Message(role="user", contents=[f"question {n}"])
    elif kind == "system":
        m = Message(role="system", contents=[f"rule {n}"])
    elif kind == "text":
        m = Message(role="assistant", contents=[f"answer {n} é"])
    elif kind == "think":
        m = Message(role="assistant", contents=[Content.from_text_reasoning(text=f"thought {n}")])
    elif kind == "call":
        m = Message(
            role="assistant", contents=[Content.from_function_call(call_id=i, name="look", arguments='{"a":1}') for i in ids]
        )
    elif kind == "search":
        m = Message(
            role="assistant",
            contents=[Content.from_search_tool_call(call_id=i, tool_name="find", arguments={"q": "x"}) for i in ids],
        )
    elif kind == "found":
        m = Message(
            role="assistant",
            contents=[Content.from_search_tool_result(call_id=i, tool_name="find", result=f"found {i}") for i in ids],
        )
    elif kind == "result":
        m = Message(role="tool", contents=[Content.from_function_result(call_id=i, result=f"result of {i}") for i in ids])
    m.message_id = mid
    return m


def conversation(r):
    out = []
    for step in range(r.randint(3, 9)):
        ids = [f"c{step}{k}" for k in "abc"[: r.randint(1, 3)]]
        k = r.randint(0, 8)
        if k == 0:
            out.append(["user"])
        elif k == 1:
            out.append(["text"])
        elif k == 2:
            out.append(["system"])
        elif k == 3:
            out += [["think"], ["think"], ["call", *ids], ["result", *ids]]
        elif k == 4:
            out += [["call", *ids]] + [["result", i] for i in ids]
        elif k == 5:
            out += [["call", *ids], ["user"], ["result", *ids[1:], ids[0]]]
        elif k == 6:
            out += [["search", *ids], ["text"], ["found", *ids]]
        elif k == 7:
            out += [["call", "same"], ["result", "same"]]
        elif k == 8:
            out += [["call", *ids], ["think"], ["result", *ids]]
    return out


TOK = CharacterEstimatorTokenizer()
STRATEGIES = {
    "truncation": lambda: TruncationStrategy(max_n=8, compact_to=4),
    "truncation_tokens": lambda: TruncationStrategy(max_n=250, compact_to=120, tokenizer=TOK, preserve_system=False),
    "window": lambda: SlidingWindowStrategy(keep_last_groups=3),
    "tool_calls": lambda: SelectiveToolCallCompactionStrategy(keep_last_tool_call_groups=1),
    "tool_results": lambda: ToolResultCompactionStrategy(keep_last_tool_call_groups=1),
    "budget": lambda: TokenBudgetComposedStrategy(
        token_budget=150, tokenizer=TOK, strategies=[ToolResultCompactionStrategy(keep_last_tool_call_groups=0)]
    ),
    "context_window": lambda: ContextWindowCompactionStrategy(
        max_context_window_tokens=400, max_output_tokens=100, keep_last_tool_call_groups=1
    ),
}


async def cases_of(count):
    r = random.Random(7)
    cases = []
    for _ in range(count):
        codes = conversation(r)
        ms = [build(x, n) for n, x in enumerate(codes)]
        c.annotate_message_groups(ms, tokenizer=TOK)
        case = {
            "messages": codes,
            "groups": [m.additional_properties["_group"]["id"] for m in ms],
            "kinds": [m.additional_properties["_group"]["kind"] for m in ms],
            "tokens": [m.additional_properties["_group"]["token_count"] for m in ms],
            "visible": {},
        }
        for name, make in STRATEGIES.items():
            ms = [build(x, n) for n, x in enumerate(codes)]
            c.annotate_message_groups(ms, tokenizer=TOK)
            changed = await make()(ms)
            case["visible"][name] = [
                changed,
                [m.message_id if m.message_id.startswith("m") else m.text for m in c.included_messages(ms)],
            ]
        cases.append(case)
    return cases


path, count = sys.argv[1:]
lines = (json.dumps(case, ensure_ascii=False, separators=(",", ":")) for case in asyncio.run(cases_of(int(count))))
with open(path, "w") as file:
    file.write("[\n" + ",\n".join(lines) + "\n]\n")
