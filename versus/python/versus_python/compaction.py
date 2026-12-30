"""Builds the compaction strategies of the framework from their settings."""

from typing import Any

from agent_framework import (
    AgentTriggeredCompactionStrategy,
    CharacterEstimatorTokenizer,
    ContextWindowCompactionStrategy,
    SelectiveToolCallCompactionStrategy,
    SlidingWindowStrategy,
    SummarizationStrategy,
    TokenBudgetComposedStrategy,
    ToolResultCompactionStrategy,
    TruncationStrategy,
)


def build_strategy(spec: dict[str, Any] | None, summary_client: Any) -> Any:
    """`summary_client` writes the summaries. Its requests go to the same script."""
    if spec is None:
        return None
    settings = {key: value for key, value in spec.items() if key != "strategy"}
    match spec["strategy"]:
        case "truncation":
            tokenizer = CharacterEstimatorTokenizer() if settings.pop("count_tokens", False) else None
            return TruncationStrategy(tokenizer=tokenizer, **settings)
        case "sliding_window":
            return SlidingWindowStrategy(**settings)
        case "selective_tool_call":
            return SelectiveToolCallCompactionStrategy(**settings)
        case "tool_result":
            return ToolResultCompactionStrategy(**settings)
        case "summarization":
            return SummarizationStrategy(client=summary_client, **settings)
        case "token_budget":
            strategies = [build_strategy(entry, summary_client) for entry in settings["strategies"]]
            return TokenBudgetComposedStrategy(
                token_budget=settings["token_budget"], tokenizer=CharacterEstimatorTokenizer(), strategies=strategies
            )
        case "context_window":
            return ContextWindowCompactionStrategy(**settings)
        case "agent_triggered":
            inner = build_strategy(settings.pop("inner"), summary_client)
            return AgentTriggeredCompactionStrategy(inner, **settings)
    raise ValueError(f"unknown strategy {spec['strategy']}")
