//! Links in the frames.

use agent_framework_core::types::Content;
use agent_framework_foundry::toolbox::ConsentOrigins;
use agent_framework_workflows::{Context, DataValue, Executor};

use super::{giving, text};
use crate::support::flows::{flow, host, text_turn};
use crate::support::states::States;
use crate::support::{Caller, Reply};

/// The link as an output, or as a question.
async fn show(link: &'static str, is_question: bool, origins: Option<&str>) -> Reply {
    let mut host = if is_question {
        let make = move || {
            let ask = move |_: String, ctx: Context| async move {
                ctx.ask::<Content, String>(Content::consent_request(link));
                Ok(())
            };
            flow("consent", &Executor::function("ask", ask).unwrap())
        };
        host(&States::default(), make, text_turn)
    } else {
        giving(vec![DataValue::new(vec![Content::consent_request(link)])])
    };
    if let Some(origin) = origins {
        host = host.consent_origins(ConsentOrigins::only([origin]).unwrap());
    }
    Caller::local(host).send(&text(false)).await
}

#[tokio::test]
async fn test_workflow_frames_relay_only_allowed_oauth_consent_links() {
    const GOOD: &str = "https://logic-apis-eastus.consent.azure-apihub.net/login?data=1";
    const EVIL: &str = "https://evil.example/phish";
    for is_question in [false, true] {
        let reply = show(GOOD, is_question, None).await;
        assert_eq!(reply.frames().len(), 1);
        assert!(reply.body.contains("consent.azure-apihub.net"));
        let reply = show(EVIL, is_question, None).await;
        let message = reply.assert_only(500, "invalid_workflow_output");
        assert!(message.contains("consent link"), "{message}");
        assert!(!reply.body.contains("evil"));
        let reply = show(EVIL, is_question, Some("https://evil.example")).await;
        assert_eq!(reply.frames().len(), 1);
    }
}
