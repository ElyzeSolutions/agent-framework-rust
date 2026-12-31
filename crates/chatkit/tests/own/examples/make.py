# /// script
# requires-python = ">=3.11"
# dependencies = ["openai-chatkit==1.6.6"]
# ///
"""Writes the examples of this folder with the official package. Run it with `uv run make.py` after a change of the version."""

import json
import warnings
from datetime import datetime, timezone
from pathlib import Path

warnings.filterwarnings("ignore")

from chatkit import types as t  # noqa: E402
from chatkit.widgets import WidgetTemplate  # noqa: E402

NAIVE = datetime(2026, 1, 2, 3, 4, 5, 678901)
AWARE = datetime(2026, 1, 2, 3, 4, 5, tzinfo=timezone.utc)


def base(name, at=AWARE):
    return {"id": name, "thread_id": "thr_1", "created_at": at}


WIDGET = WidgetTemplate({
    "version": "1.0",
    "name": "greeting",
    "template": '{"type":"Card","key":"c","size":null,"children":[{"type":"Text","value":"Hello"}]}',
}).build()
URL = t.URLSource(title="A page", url="https://example.com", description="d", timestamp="2026", group="g", attribution="a")
FILE = t.FileSource(title="A file", filename="a.pdf")
ENTITY = t.EntitySource(id="e1", title="A person", icon="user", label="l", inline_label="i", interactive=True, data={"k": 1})
CUSTOM = t.CustomTask(title="Step", icon="check", content="Done", status_indicator="complete")
TASKS = [
    CUSTOM,
    t.CustomTask(),
    t.SearchTask(title="Search", title_query="q", queries=["a", "b"], sources=[URL]),
    t.ThoughtTask(title="Think", content="Hm"),
    t.FileTask(title="Files", sources=[FILE]),
    t.ImageTask(title="Image", status_indicator="loading"),
]
FULL_FILE = t.FileAttachment(
    id="atc_1",
    name="a.pdf",
    mime_type="application/pdf",
    upload_descriptor=t.AttachmentUploadDescriptor(url="https://example.com/up", method="PUT", headers={"x": "y"}),
    thread_id="thr_1",
    metadata={"k": "v"},
)
IMAGE = t.ImageAttachment(id="atc_2", name="a.png", mime_type="image/png", preview_url="https://example.com/a.png")
ANSWER = t.AssistantMessageContent(
    text="Hello", annotations=[t.Annotation(source=URL, index=5), t.Annotation(source=FILE), t.Annotation(source=ENTITY)]
)

items = [
    t.UserMessageItem(**base("u1", NAIVE), content=[], inference_options=t.InferenceOptions()),
    t.UserMessageItem(
        **base("u2"),
        content=[
            t.UserMessageTextContent(text="Ask "),
            t.UserMessageTagContent(id="tag_1", text="john", data={"name": "John"}, group="people", interactive=True),
        ],
        attachments=[FULL_FILE, IMAGE],
        quoted_text="quote",
        inference_options=t.InferenceOptions(tool_choice=t.ToolChoice(id="search"), model="m"),
    ),
    t.AssistantMessageItem(**base("a1"), content=[ANSWER, t.AssistantMessageContent(text="")]),
    t.ClientToolCallItem(**base("c1"), call_id="call_1", name="f", arguments={"a": [1, 2.5, "x"]}),
    t.ClientToolCallItem(**base("c2"), status="completed", call_id="call_2", name="f", arguments={}, output={"b": True}),
    t.WidgetItem(**base("w1"), widget=WIDGET, copy_text="Hello"),
    t.GeneratedImageItem(**base("g1")),
    t.GeneratedImageItem(**base("g2"), image=t.GeneratedImage(id="img_1", url="https://example.com/i.png")),
    t.StructuredInputItem(
        **base("s1"),
        status="answered",
        inputs=[
            t.StructuredInputMultipleChoice(
                id="q1",
                question="Which?",
                options=[t.StructuredInputMultipleChoiceOption(value="A")],
                multiple=True,
                answer=t.StructuredInputAnswer(values=["A"]),
            ),
            t.StructuredInputFreeform(id="q2", question="Why?", description="d", answer=t.StructuredInputAnswer(skipped=True)),
            t.StructuredInputFreeform(id="q3", question="Who?"),
        ],
    ),
    *(t.TaskItem(**base(f"t{number}"), task=task) for number, task in enumerate(TASKS)),
    t.WorkflowItem(
        **base("f1"),
        workflow=t.Workflow(type="custom", tasks=TASKS, summary=t.CustomSummary(title="All", icon="bolt"), expanded=True),
    ),
    t.WorkflowItem(**base("f2"), workflow=t.Workflow(type="reasoning", tasks=[], summary=t.DurationSummary(duration=3))),
    t.EndOfTurnItem(**base("e1")),
    t.HiddenContextItem(**base("h1"), content={"a": [1, "b"]}),
    t.HiddenContextItem(**base("h2"), content="text"),
    t.SDKHiddenContextItem(**base("h3"), content="text"),
]
threads = [
    t.Thread(id="thr_1", created_at=NAIVE, items=t.Page()),
    t.Thread(
        id="thr_2",
        title="Title",
        created_at=AWARE,
        status=t.LockedStatus(reason="r"),
        allowed_image_domains=["example.com"],
        metadata={"k": 1},
        items=t.Page(data=items[:2], has_more=True, after="u2"),
    ),
    t.Thread(id="thr_3", created_at=AWARE, status=t.ClosedStatus(), items=t.Page()),
]
delta = t.AssistantMessageContentPartTextDelta(content_index=0, delta="Hel")
events = [
    t.ThreadCreatedEvent(thread=threads[0]),
    t.ThreadUpdatedEvent(thread=threads[1]),
    t.ThreadItemAddedEvent(item=t.AssistantMessageItem(**base("a1"), content=[])),
    t.ThreadItemUpdatedEvent(item_id="a1", update=delta),
    t.ThreadItemDoneEvent(item=items[2]),
    t.ThreadItemRemovedEvent(item_id="a1"),
    t.ThreadItemReplacedEvent(item=items[2]),
    t.ErrorEvent(),
    t.ErrorEvent(code="stream.error", message="m", allow_retry=True),
]


def write(name, values):
    # As the server of the package: without fields that are not set.
    values = [json.loads(value.model_dump_json(by_alias=True, exclude_none=True)) for value in values]
    text = json.dumps(values, indent=1, sort_keys=True, ensure_ascii=False)
    Path(__file__).with_name(name).write_text(text + "\n", encoding="utf-8")


write("items.json", items)
write("threads.json", threads)
write("events.json", events)
