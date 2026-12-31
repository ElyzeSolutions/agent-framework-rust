//! Python changes a stream in the order of the list, so there Purview must be the last one. Here the first middleware is always the
//! outermost one, so Purview must be the first one.

mod test_purview_policy_middleware_shared_stream {
    use std::sync::{Arc, Mutex};

    use agent_framework_core::types::{AgentResponse, Message};
    use agent_framework_core::{AgentContext, Middleware, from_fn};

    use super::super::{guard, hello, updates};
    use crate::support::play::{Checks, pass};

    type Chain = Vec<Arc<dyn Middleware<AgentContext>>>;

    /// Changes the answer with this rule, and keeps the text that it saw.
    fn changes(
        seen: &Arc<Mutex<String>>,
        rule: fn(&str) -> String,
    ) -> Arc<dyn Middleware<AgentContext>> {
        let seen = Arc::clone(seen);
        Arc::new(from_fn(move |context: &mut AgentContext, next| {
            let seen = Arc::clone(&seen);
            Box::pin(async move {
                next.run(context).await?;
                let change = move |answer: AgentResponse| async move {
                    let text = answer.text();
                    let changed = rule(&text);
                    *seen.lock().unwrap() = text;
                    Ok(Some(AgentResponse::new(vec![Message::assistant(changed)])))
                };
                context
                    .change_reply(|reply| reply.hold_and_change(change, AgentResponse::to_updates));
                Ok(())
            })
        }))
    }

    fn suffix(seen: &Arc<Mutex<String>>) -> Arc<dyn Middleware<AgentContext>> {
        changes(seen, |text| format!("{text} [checked]"))
    }

    /// Gives an answer of its own, for example from a cache.
    fn substitute(seen: &Arc<Mutex<String>>) -> Arc<dyn Middleware<AgentContext>> {
        changes(seen, |_| "confidential".to_owned())
    }

    async fn text(chain: Chain, reply: &'static str) -> String {
        let work = move |context: &mut AgentContext| context.reply = Some(updates(&[reply]));
        pass(chain, hello(), work).await.text().await
    }

    #[tokio::test]
    async fn test_both_middleware_change_the_same_streamed_run_when_allowed() {
        let (checks, seen) = (Checks::blocks_answer(false), Arc::default());
        let chain: Chain = vec![Arc::new(guard(&checks)), suffix(&seen)];
        assert_eq!(text(chain, "all clear").await, "all clear [checked]");
        assert_eq!(*seen.lock().unwrap(), "all clear");
        assert_eq!(checks.asked().len(), 2);
    }

    #[tokio::test]
    async fn test_the_evaluated_response_is_the_one_the_caller_receives() {
        let (checks, seen) = (Checks::blocks_answer(false), Arc::default());
        let chain: Chain = vec![Arc::new(guard(&checks)), suffix(&seen)];
        let text = text(chain, "all clear").await;
        assert!(text.contains("[checked]"));
        assert_eq!(checks.asked()[1].text, text);
    }

    #[tokio::test]
    async fn test_purview_still_blocks_when_another_middleware_shares_the_stream() {
        let (checks, seen) = (Checks::blocks_answer(true), Arc::default());
        let chain: Chain = vec![Arc::new(guard(&checks)), suffix(&seen)];
        let text = text(chain, "confidential").await;
        assert_eq!(text, "Response blocked by policy");
    }

    #[tokio::test]
    async fn test_policy_replacement_survives_a_middleware_that_substitutes_the_response() {
        let (checks, seen) = (Checks::blocks_answer(true), Arc::default());
        let chain: Chain = vec![Arc::new(guard(&checks)), substitute(&seen)];
        let text = text(chain, "something else").await;
        assert_eq!(*seen.lock().unwrap(), "something else");
        assert_eq!(text, "Response blocked by policy");
    }

    /// The limit that the documentation names: what is outside of the check can change the answer again.
    #[tokio::test]
    async fn test_a_middleware_attached_after_purview_can_replace_the_evaluated_response() {
        let (checks, seen) = (Checks::blocks_answer(true), Arc::default());
        let chain: Chain = vec![substitute(&seen), Arc::new(guard(&checks))];
        assert_eq!(text(chain, "something else").await, "confidential");
    }
}
