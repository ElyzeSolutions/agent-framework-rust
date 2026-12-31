//! A letter goes to the agent that answers it, or to the step for spam. The models are not real.

mod test_standalone_workflow {
    use agent_framework_core::types::ErrorKind;
    use agent_framework_testkit::FakeClient;
    use agent_framework_workflows::{
        AgentExecutorResponse, Condition, Context, Executor, WorkflowBuilder,
    };

    use crate::bench::{Shop, model, node};

    fn end(id: &str, before: &'static str) -> Executor {
        let run = move |answer: AgentExecutorResponse, ctx: Context<(), String>| async move {
            ctx.output(format!("{before}: {}", answer.agent_response.text()));
            Ok(())
        };
        Executor::function(id, run).unwrap()
    }

    /// The first model finds this, and the second one writes the answer.
    fn triage(found: &str) -> (Shop, FakeClient) {
        let (detector, writer) = (model(&[found]), model(&["See you tomorrow."]));
        let used = writer.clone();
        let shop = Shop::new("email_triage", move || {
            let (detect, write) = (node("detect", &detector), node("write", &writer));
            let (send, spam) = (end("send", "Email sent"), end("spam", "Handled as spam"));
            let is = |wanted: &'static str| {
                Condition::new(wanted, move |answer: &AgentExecutorResponse| {
                    answer.agent_response.text() == wanted
                })
            };
            let build = WorkflowBuilder::new(&detect)
                .name("email_triage")
                .output_from([&send, &spam]);
            build
                .edge_when(&detect, &write, is("fine"))
                .edge_when(&detect, &spam, is("spam"))
                .edge(&write, &send)
                .build()
                .unwrap()
        });
        (shop, used)
    }

    #[tokio::test]
    async fn test_legitimate_email_drafts_response() {
        let (shop, writer) = triage("fine");
        let run = shop.client.start("Our meeting is tomorrow.").await.unwrap();
        assert_eq!(shop.texts(&run).await, ["Email sent: See you tomorrow."]);
        assert_eq!(writer.calls(), 1);
        shop.close().await;
    }

    #[tokio::test]
    async fn test_spam_email_handled() {
        let (shop, writer) = triage("spam");
        let run = shop.client.start("You won 1,000,000!").await.unwrap();
        assert_eq!(shop.texts(&run).await, ["Handled as spam: spam"]);
        assert_eq!(writer.calls(), 0);
        // The same id does not start a second run.
        let again = shop.client.start_as(&run, "again").await.unwrap_err();
        assert_eq!(again.kind(), ErrorKind::InvalidValue);
        shop.close().await;
    }
}
