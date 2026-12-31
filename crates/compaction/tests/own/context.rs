//! What a strategy does with the facts about the request.

use std::sync::Arc;

use agent_framework_compaction::{
    AgentTriggeredCompactionStrategy, ContextWindowCompactionStrategy, Phase, RequestCounter,
    TokenBudgetComposedStrategy, apply_compaction_with, visible_tokens,
};
use agent_framework_core::transcript::{CharacterEstimate, MessageList, Tokenizer};
use agent_framework_core::types::{Content, JsonMap, Message, Role};
use agent_framework_core::{
    ChatOptions, ChatRequest, CompactionContext, CompactionStrategy, Instructions, Tool,
    ToolVisibility,
};
use serde_json::json;

use crate::talk::{answer, run_of, with};

struct Letters;

impl Tokenizer for Letters {
    fn count(&self, text: &str) -> u64 {
        text.chars().count() as u64
    }
}

fn talk() -> MessageList {
    let messages = (0..20).map(|number| Message::user(format!("question number {number}")));
    run_of(messages.collect()).for_call()
}

fn budget(tokens: u64) -> TokenBudgetComposedStrategy {
    TokenBudgetComposedStrategy::new(tokens, Arc::new(Letters), Vec::new())
}

fn context(limit: Option<u64>, fixed: u64) -> CompactionContext {
    let mut context = CompactionContext::default();
    context.token_limit = limit;
    context.fixed_tokens = fixed;
    context
}

async fn left(strategy: impl CompactionStrategy + 'static, context: CompactionContext) -> u64 {
    let mut list = talk();
    apply_compaction_with(&mut list, &with(strategy), Phase::InRun, &context)
        .await
        .unwrap();
    visible_tokens(&list)
}

#[tokio::test]
async fn the_smaller_one_of_two_limits_counts() {
    let mut list = talk();
    assert!(!budget(u64::MAX).compact(&mut list).await.unwrap());
    let all = visible_tokens(&list);

    // The own budget is for messages only, so the other parts of the request do not change it.
    let own = left(budget(all / 2), context(None, 1_000_000)).await;
    assert!(own <= all / 2 && own > all / 3);
    let request = left(budget(all), context(Some(all / 2 + 100), 100)).await;
    assert_eq!(request, own);
    let larger = left(budget(all / 2), context(Some(all * 2), 100)).await;
    assert_eq!(larger, own);
    let same = left(budget(all), context(Some(all + 100), 100)).await;
    assert_eq!(same, all);
}

#[tokio::test]
async fn the_window_of_a_model_has_the_instructions_and_tools_too() {
    let strategy = || {
        ContextWindowCompactionStrategy::new(2_000, 500)
            .unwrap()
            .with_tokenizer(Arc::new(Letters))
    };
    let mut list = talk();
    budget(u64::MAX).compact(&mut list).await.unwrap();
    let all = visible_tokens(&list);
    assert!(all > 1_200, "{all}");

    let plain = left(strategy(), context(None, 0)).await;
    let with_tools = left(strategy(), context(None, 500)).await;
    let limited = left(strategy(), context(Some(1_000), 0)).await;
    assert!(plain <= 750 && with_tools <= 500, "{plain} {with_tools}");
    assert_eq!(with_tools, limited);
    // Without any room only the newest message stays.
    let least = left(strategy(), context(Some(10), 100)).await;
    assert!(least > 0 && least < with_tools);
}

#[tokio::test]
async fn a_strategy_inside_of_another_one_knows_the_request_too() {
    let inner = budget(u64::MAX);
    let strategy = AgentTriggeredCompactionStrategy::new(inner).unwrap();
    let call = Content::function_call("t", "compact_context", "{}");
    let mut messages: Vec<_> = talk().visible().cloned().collect();
    messages.push(Message::new(Role::ASSISTANT, vec![call]));
    messages.push(answer("t"));
    let mut list = run_of(messages).for_call();
    let limit = context(Some(300), 0);
    assert!(strategy.compact_with(&mut list, &limit).await.unwrap());
    assert!(list.visible().count() < 10);
}

#[tokio::test]
async fn a_request_fits_with_its_instructions_and_the_tokens_of_each_message() {
    let counter = RequestCounter::new(Arc::new(Letters)).with_tokens_per_item(7);
    let options = ChatOptions {
        instructions: Some(Instructions::from("Be short. ".repeat(20))),
        ..ChatOptions::default()
    };
    let mut request = ChatRequest::new(talk(), options);
    let all = counter.count(&mut request).total();
    // The budget of the strategy is too large. The limit of the request makes it work.
    let steps: Vec<Arc<dyn CompactionStrategy>> = vec![Arc::new(budget(all))];
    let tokens = counter.fit(&mut request, all / 2, &steps).await.unwrap();
    assert!(tokens.total() <= all / 2 && tokens.total() > all / 3);
}

#[test]
fn a_tool_that_the_service_searches_for_takes_no_place() {
    let tool = Tool::with_schema(
        "rare",
        "A rare tool.",
        json!({"type": "object"}),
        |_: JsonMap, _| async { "" },
    );
    let deferred = tool.change(|spec| spec.visibility = ToolVisibility::Deferred);
    let options = ChatOptions {
        tools: vec![deferred],
        ..ChatOptions::default()
    };
    let mut request = ChatRequest::new(talk(), options);
    let counter = RequestCounter::new(Arc::new(CharacterEstimate));
    assert!(counter.count(&mut request).tools > 0);
    let counter = counter.with_tool_search();
    assert_eq!(counter.count(&mut request).tools, 0);
}
