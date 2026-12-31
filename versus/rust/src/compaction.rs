//! Builds the compaction strategies of the framework from their settings.

use std::sync::Arc;

use agent_framework_compaction::{
    AgentTriggeredCompactionStrategy, CompactionProvider, ContextWindowCompactionStrategy,
    SelectiveToolCallCompactionStrategy, SlidingWindowStrategy, SummarizationStrategy,
    TokenBudgetComposedStrategy, ToolResultCompactionStrategy, TruncationStrategy,
};
use agent_framework_core::transcript::{CharacterEstimate, Tokenizer};
use agent_framework_core::types::Result;
use agent_framework_core::{ChatClient, CompactionStrategy, Tool};
use versus::{Compaction, StoredHistoryCompaction};

type Shared = Arc<dyn CompactionStrategy>;

/// The strategy, and the tool with which the model asks for it.
pub(crate) struct Built {
    pub(crate) strategy: Shared,
    pub(crate) tool: Option<Tool>,
}

/// `summaries` writes the summaries. Its requests go to the same script.
pub(crate) fn build(spec: &Compaction, summaries: &Arc<dyn ChatClient>) -> Result<Built> {
    if let Compaction::AgentTriggered {
        inner,
        exclude_trigger,
    } = spec
    {
        let inner = strategy(inner, summaries)?;
        let triggered =
            AgentTriggeredCompactionStrategy::shared(inner)?.exclude_trigger(*exclude_trigger);
        return Ok(Built {
            tool: Some(triggered.tool().clone()),
            strategy: Arc::new(triggered),
        });
    }
    Ok(Built {
        strategy: strategy(spec, summaries)?,
        tool: None,
    })
}

/// Compaction of the history that the session keeps.
pub(crate) fn of_history(
    spec: &StoredHistoryCompaction,
    summaries: &Arc<dyn ChatClient>,
) -> Result<CompactionProvider> {
    let mut provider = CompactionProvider::new().with_tokenizer(tokenizer());
    if let Some(before) = &spec.before {
        provider = provider.with_before(strategy(before, summaries)?);
    }
    if let Some(after) = &spec.after {
        provider = provider.with_after(strategy(after, summaries)?);
    }
    Ok(provider)
}

fn tokenizer() -> Arc<dyn Tokenizer> {
    Arc::new(CharacterEstimate)
}

fn count(number: u64) -> usize {
    usize::try_from(number).unwrap_or(usize::MAX)
}

fn strategy(spec: &Compaction, summaries: &Arc<dyn ChatClient>) -> Result<Shared> {
    Ok(match spec {
        Compaction::Truncation {
            max_n,
            compact_to,
            count_tokens,
            preserve_first_user_group,
        } => {
            let strategy = TruncationStrategy::new(*max_n, *compact_to)?
                .preserve_first_user_group(*preserve_first_user_group);
            Arc::new(if *count_tokens {
                strategy.with_tokenizer(tokenizer())
            } else {
                strategy
            })
        }
        Compaction::SlidingWindow {
            keep_last_groups,
            preserve_system,
        } => {
            let strategy = SlidingWindowStrategy::new(count(*keep_last_groups))?;
            Arc::new(match preserve_system {
                Some(keeps) => strategy.preserve_system(*keeps),
                None => strategy,
            })
        }
        Compaction::SelectiveToolCall {
            keep_last_tool_call_groups,
        } => Arc::new(SelectiveToolCallCompactionStrategy::new(count(
            *keep_last_tool_call_groups,
        ))),
        Compaction::ToolResult {
            keep_last_tool_call_groups,
        } => Arc::new(ToolResultCompactionStrategy::new(count(
            *keep_last_tool_call_groups,
        ))),
        Compaction::Summarization {
            target_count,
            threshold,
        } => Arc::new(
            SummarizationStrategy::new(Arc::clone(summaries))
                .with_target_count(count(*target_count))?
                .with_threshold(count(*threshold)),
        ),
        Compaction::TokenBudget {
            token_budget,
            strategies,
        } => {
            let steps = strategies.iter().map(|step| strategy(step, summaries));
            let steps = steps.collect::<Result<Vec<_>>>()?;
            Arc::new(TokenBudgetComposedStrategy::new(
                *token_budget,
                tokenizer(),
                steps,
            ))
        }
        Compaction::ContextWindow {
            max_context_window_tokens,
            max_output_tokens,
            keep_last_tool_call_groups,
        } => {
            let strategy = ContextWindowCompactionStrategy::new(
                *max_context_window_tokens,
                *max_output_tokens,
            )?;
            Arc::new(match keep_last_tool_call_groups {
                Some(groups) => strategy.keep_last_tool_call_groups(count(*groups)),
                None => strategy,
            })
        }
        Compaction::AgentTriggered { .. } => build(spec, summaries)?.strategy,
    })
}
