"""What the framework gives to OpenTelemetry: spans, measurements and events."""

import json
from collections import defaultdict
from typing import Any

from agent_framework.observability import OBSERVABILITY_SETTINGS
from opentelemetry import logs, metrics, trace
from opentelemetry.sdk.logs import LoggerProvider
from opentelemetry.sdk.logs.export import InMemoryLogRecordExporter, SimpleLogRecordProcessor
from opentelemetry.sdk.metrics import Counter, Histogram, MeterProvider
from opentelemetry.sdk.metrics.export import AggregationTemporality, InMemoryMetricReader
from opentelemetry.sdk.trace import ReadableSpan, TracerProvider
from opentelemetry.sdk.trace.export import SimpleSpanProcessor
from opentelemetry.sdk.trace.export.in_memory_span_exporter import InMemorySpanExporter


def plain(value: Any) -> Any:
    """A value as JSON. A text that holds JSON becomes `{"json": ...}`, because its spaces belong to a language."""
    if isinstance(value, str) and value[:1] in ("[", "{"):
        try:
            return {"json": json.loads(value)}
        except ValueError:
            return value
    if isinstance(value, (list, tuple)):
        return [plain(entry) for entry in value]
    if isinstance(value, float) and value.is_integer():
        return int(value)  # Python and Rust write a whole number in the same way.
    return value


def attributes_of(attributes: Any) -> dict[str, Any]:
    named = {name: plain(value) for name, value in (attributes or {}).items()}
    if "exception.stacktrace" in named:
        named["exception.stacktrace"] = "<stacktrace>"
    return named


class Telemetry:
    """The stores of this process. The framework keeps its first provider, so there is only one for all scenarios."""

    def __init__(self) -> None:
        self.spans = InMemorySpanExporter()
        self.tracing = TracerProvider()
        self.tracing.add_span_processor(SimpleSpanProcessor(self.spans))
        trace.set_tracer_provider(self.tracing)
        delta = AggregationTemporality.DELTA
        self.metrics = InMemoryMetricReader(preferred_temporality={Histogram: delta, Counter: delta})
        metrics.set_meter_provider(MeterProvider(metric_readers=[self.metrics]))
        self.logs = InMemoryLogRecordExporter()
        logging = LoggerProvider()
        logging.add_log_record_processor(SimpleLogRecordProcessor(self.logs))
        logs.set_logger_provider(logging)

    def start(self, switch: str | None) -> None:
        """Sets the switch of a scenario and forgets what came before."""
        OBSERVABILITY_SETTINGS.enable_sensitive_data = switch == "private_data"
        self.take()

    def take(self) -> dict[str, Any]:
        """What came since the last call."""
        spans = own(self.spans.get_finished_spans())
        self.spans.clear()
        events = self.logs.get_finished_logs()
        self.logs.clear()
        names = {span.context.span_id: span.name for span in spans if span.context}
        return {
            "spans": in_order(spans),
            "metrics": self.measured(),
            "events": [
                {
                    "name": event.log_record.event_name,
                    "attributes": attributes_of(event.log_record.attributes),
                    "body": plain(event.log_record.body),
                    "span": names.get(event.log_record.span_id),
                    "source": event.instrumentation_scope.name if event.instrumentation_scope else None,
                }
                for event in events
            ],
        }

    def measured(self) -> dict[str, Any]:
        """Each metric by its name, with one point for each group of attributes."""
        data = self.metrics.get_metrics_data()
        found: dict[str, Any] = {}
        scopes = [scope for resource in data.resource_metrics for scope in resource.scope_metrics] if data else []
        for scope in scopes:
            for metric in scope.metrics:
                shown = {"unit": metric.unit, "description": metric.description, "source": scope.scope.name}
                points = [point_of(point, metric.unit) for point in metric.data.data_points]
                shown["points"] = sorted(points, key=lambda one: json.dumps(one["attributes"], sort_keys=True))
                if limits := getattr(metric.data.data_points[0], "explicit_bounds", None):
                    shown["limits"] = plain(limits)
                found[metric.name] = shown
        return found


def point_of(point: Any, unit: str) -> dict[str, Any]:
    shown: dict[str, Any] = {"attributes": attributes_of(point.attributes)}
    if not hasattr(point, "bucket_counts"):
        return shown | {"total": plain(point.value)}
    return shown | {"count": point.count, "sum": "<time>" if unit == "s" else plain(point.sum)}


def own(spans: Any) -> list[ReadableSpan]:
    """The spans of the framework. The MCP SDK has spans of its own below them."""
    return [span for span in spans if span.instrumentation_scope.name == "agent_framework"]


def in_order(spans: Any) -> list[dict[str, Any]]:
    """Each span right after its parent, and the children of one parent in the order of their start."""
    below: dict[int | None, list[ReadableSpan]] = defaultdict(list)
    names = {span.context.span_id: span.name for span in spans}
    for span in sorted(spans, key=lambda span: span.start_time):
        parent = span.parent.span_id if span.parent else None
        below[parent if parent in names else None].append(span)

    def show(span: ReadableSpan) -> dict[str, Any]:
        shown: dict[str, Any] = {
            "name": span.name,
            "kind": span.kind.name.lower(),
            "status": span.status.status_code.name.lower(),
            "source": span.instrumentation_scope.name if span.instrumentation_scope else None,
            "attributes": attributes_of(span.attributes),
        }
        if span.status.description is not None:
            shown["description"] = span.status.description
        if span.parent:
            shown["parent"] = names.get(span.parent.span_id, "outside")
        if span.events:
            shown["events"] = [{"name": one.name, "attributes": attributes_of(one.attributes)} for one in span.events]
        if span.links:
            shown["links"] = [names.get(link.context.span_id, "outside") for link in span.links]
        return shown

    def walk(parent: int | None) -> list[dict[str, Any]]:
        return [one for span in below[parent] for one in (show(span), *walk(span.context.span_id))]

    return walk(None)
