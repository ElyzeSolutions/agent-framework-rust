"""Builds the agent of a scenario with the public API of the framework."""

from itertools import pairwise
from typing import Any

from agent_framework import (
    Agent,
    CharacterEstimatorTokenizer,
    CompactionProvider,
    InMemoryHistoryProvider,
    MCPStreamableHTTPTool,
    MessageInjectionMiddleware,
    ToolApprovalMiddleware,
    WorkflowBuilder,
)
from agent_framework.openai import OpenAIChatClient
from openai import AsyncOpenAI

from .compaction import build_strategy
from .middlewares import ScriptedContext, build_middleware
from .tools import ToolLog, build_tool

MODEL = "test-model"
SUMMARY_MODEL = "test-summary-model"


def build_agent(spec: dict[str, Any], openai: AsyncOpenAI, log: ToolLog) -> Agent:
    tools = [(tool.get("hidden", False), build_any_tool(tool, openai, log)) for tool in spec.get("tools", [])]
    invocation = dict(spec.get("function_invocation", {}))
    if hidden := [tool for is_hidden, tool in tools if is_hidden]:
        invocation["additional_tools"] = hidden
    client = OpenAIChatClient(model=MODEL, async_client=openai, function_invocation_configuration=invocation)
    summary_client = OpenAIChatClient(model=SUMMARY_MODEL, async_client=openai)
    strategy = build_strategy(spec.get("compaction"), summary_client)
    visible = [tool for is_hidden, tool in tools if not is_hidden]
    root = str(openai.base_url).removesuffix("/v1/")
    visible += [MCPStreamableHTTPTool(server["name"], f"{root}/mcp/{server['name']}") for server in spec.get("mcp", [])]
    if (spec.get("compaction") or {}).get("strategy") == "agent_triggered":
        visible.append(strategy.tool)
    options = dict(spec.get("options", {}))
    if spec.get("history", "none") != "none":
        options.setdefault("store", spec["history"] == "service")
    return Agent(
        client,
        spec.get("instructions"),
        name=spec.get("name"),
        tools=visible or None,
        default_options=options,
        context_providers=build_context(spec, summary_client, log),
        middleware=build_middlewares(spec),
        require_per_service_call_history_persistence=spec.get("history_after_each_model_call", False),
        compaction_strategy=strategy,
    )


def build_any_tool(spec: dict[str, Any], openai: AsyncOpenAI, log: ToolLog) -> Any:
    if (inner := spec.get("agent")) is None:
        return build_tool(spec, log)
    return build_agent(inner, openai, log).as_tool(name=spec["name"], description=spec.get("description", ""))


def build_workflow(spec: dict[str, Any], openai: AsyncOpenAI, log: ToolLog) -> Any:
    """Agents one after the other, as one agent."""
    agents = [build_agent(agent, openai, log) for agent in spec["agents"]]
    builder = WorkflowBuilder(name=spec["name"], start_executor=agents[0], output_from=[agents[-1]])
    for one, next_one in pairwise(agents):
        builder.add_edge(one, next_one)
    return builder.build().as_agent()


def build_context(spec: dict[str, Any], summary_client: Any, log: ToolLog) -> list[Any]:
    providers: list[Any] = []
    if spec.get("history") == "memory":
        providers.append(InMemoryHistoryProvider(**spec.get("history_settings", {})))
    if stored := spec.get("stored_history_compaction"):
        providers.append(
            CompactionProvider(
                before_strategy=build_strategy(stored.get("before"), summary_client),
                after_strategy=build_strategy(stored.get("after"), summary_client),
                tokenizer=CharacterEstimatorTokenizer(),
            )
        )
    for index, entry in enumerate(spec.get("context", [])):
        providers.append(ScriptedContext(f"context_{index}", entry, log))
    return providers


def build_middlewares(spec: dict[str, Any]) -> list[Any]:
    middlewares: list[Any] = []
    if (standing := spec.get("standing_approvals")) is not None:
        approved = frozenset(standing.get("auto_approve", []))
        middlewares.append(ToolApprovalMiddleware(auto_approval_rules=[lambda call: call.name in approved]))
    if spec.get("message_injection"):
        middlewares.append(MessageInjectionMiddleware())
    return middlewares + [build_middleware(entry) for entry in spec.get("middleware", [])]
