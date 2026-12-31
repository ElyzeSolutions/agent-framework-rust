//! An agent with its own loop, which calls its tools itself.

use agent_framework_agent::{ChatAgent, with_middleware};
use agent_framework_core::types::{AgentResponse, JsonMap, Message};
use agent_framework_core::{
    Agent, AgentExt, AgentInfo, AgentStream, MiddlewareSet, RunRequest, Session, Tool, ToolContext,
};
use agent_framework_testkit::FakeClient;
use serde_json::json;

use crate::guards::deny;
use crate::runs::{history, hooks, play, stored};

/// Its loop is one call of one tool and one text.
struct CustomLoop {
    info: AgentInfo,
    tool: Tool,
    middleware: MiddlewareSet,
}

impl Agent for CustomLoop {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, mut request: RunRequest) -> AgentStream {
        let mut set = self.middleware.clone();
        set.extend(std::mem::take(&mut request.middleware));
        request.middleware = set;
        let tool = self.tool.clone();
        with_middleware(self, request, move |request| {
            let tool = tool.clone();
            AgentStream::from_future(async move {
                let arguments = JsonMap::from_iter([("task".to_owned(), json!("delegated task"))]);
                let context = ToolContext {
                    session: request.session,
                    values: request.values,
                    ..ToolContext::default()
                };
                tool.invoke(arguments, context).await.unwrap();
                let answer = vec![Message::assistant("custom outer answer")];
                Ok(AgentStream::from_response(AgentResponse::new(answer)))
            })
        })
    }
}

/// The call of the tool does not go through the hooks, because this agent has no tool loop of the framework. The inner run is a run of
/// its own all the same: nobody said no to it, so its history stays.
#[tokio::test]
async fn test_custom_run_loop_agent_nested_sub_agent_persists_inline() {
    let sub = ChatAgent::builder(FakeClient::default()).name("sub");
    let sub = sub.provider(history("inner_history")).build().unwrap();
    let agent = CustomLoop {
        info: AgentInfo {
            id: "outer".into(),
            ..AgentInfo::default()
        },
        tool: sub.as_tool().shares_session().build().unwrap(),
        middleware: hooks(deny("output", "egress_blocked")),
    };
    let session = Session::new();
    let run = agent.run("go delegate").session(&session);
    assert_eq!(play(run, false).await.reason(), "egress_blocked");
    let expected = ["delegated task", "test response - delegated task"];
    assert_eq!(stored(&session, "inner_history"), expected);
}
