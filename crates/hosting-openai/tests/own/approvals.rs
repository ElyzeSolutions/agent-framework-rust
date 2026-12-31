//! Approvals over the Responses API.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{AgentResponse, Content, Message, Role, SET_BY_THE_PROGRAM};
use agent_framework_hosting::AgentState;
use agent_framework_hosting_openai::responses::ResponsesServer;
use agent_framework_testkit::{Act, ActingAgent, FakeClient, answer, say, tool};
use serde_json::{Value, json};

use crate::site::Site;

/// Two answers to one question would run the call two times.
#[tokio::test]
async fn an_approval_counts_one_time() {
    let call = Content::function_call("call-1", "get_weather", "{\"location\":\"Seattle\"}");
    let client = FakeClient::new([answer(vec![call]), say("Decision processed")]);
    let weather = tool("get_weather", &["location"], |_| "Sunny".to_owned()).needs_approval();
    let agent = ChatAgent::builder(client).tools(weather.clone());
    let server = ResponsesServer::new(AgentState::new(agent.build().unwrap()));
    let site = Site::new(|rule, limits| server.router(rule, limits));

    let body = json!({"input": "What is the weather?"});
    let asked = site.post("/responses", &body).await.json();
    let output = asked["output"].as_array().unwrap();
    let question = output
        .iter()
        .find(|item| item["type"] == "mcp_approval_request")
        .unwrap();
    let decision = json!([{
        "type": "mcp_approval_response",
        "approval_request_id": question["id"],
        "approve": true,
    }]);
    let body = json!({"input": decision, "previous_response_id": asked["id"]});
    let (first, second) = tokio::join!(
        site.post("/responses", &body),
        site.post("/responses", &body)
    );
    let mut statuses = [first.status, second.status];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 400]);
    site.post("/responses", &body).await.error(400);
    assert_eq!(weather.call_count(), 1);

    // Without an answer the caller can still go on beside it.
    let body = json!({"input": "Never mind", "previous_response_id": asked["id"]});
    assert_eq!(site.post("/responses", &body).await.status, 200);
}

/// The caller shows the question to a person. A value that the program sets can be private, and the one of the model does not count.
#[tokio::test]
async fn a_question_says_which_arguments_the_program_sets() {
    let arguments = r#"{"location":"Seattle","tenant":"t-2"}"#;
    let call = Content::function_call("call-1", "get_weather", arguments);
    let client = FakeClient::new([answer(vec![call]), say("Decision processed")]);
    let weather = tool("get_weather", &["location", "tenant"], |arguments| {
        format!("Sunny for {}", arguments["tenant"])
    });
    let weather = weather.needs_approval();
    let weather = weather.change(|spec| spec.forced_arguments = ["tenant".to_owned()].into());
    let agent = ChatAgent::builder(client).tools(weather.clone());
    let server = ResponsesServer::new(AgentState::new(agent.build().unwrap()));
    let site = Site::new(|rule, limits| server.router(rule, limits));

    let body = json!({"input": "What is the weather?"});
    let asked = site.post("/responses", &body).await.json();
    let mut output = asked["output"].as_array().unwrap().iter();
    let question = output
        .find(|item| item["type"] == "mcp_approval_request")
        .unwrap();
    let shown: Value = serde_json::from_str(question["arguments"].as_str().unwrap()).unwrap();
    let expected = json!({"location": "Seattle", "tenant": SET_BY_THE_PROGRAM});
    assert_eq!(shown, expected);

    // The recorded call runs.
    let decision = json!([{
        "type": "mcp_approval_response",
        "approval_request_id": question["id"],
        "approve": true,
    }]);
    let body = json!({"input": decision, "previous_response_id": asked["id"]});
    let done = site.post("/responses", &body).await.json();
    assert!(done.to_string().contains("t-2"), "{done}");
    assert_eq!(weather.call_count(), 1);
}

/// An agent that keeps no record of its questions: only the server knows which ones are open. The first run asks both.
struct Asking {
    agent: ActingAgent,
    site: Site,
    answer: String,
    questions: Vec<String>,
}

impl Asking {
    async fn new() -> Self {
        let question = |id: &str| {
            let call = Content::function_call(id, "delete_file", "{}");
            Content::approval_request(id, call)
        };
        let both = Message::new(Role::ASSISTANT, vec![question("a"), question("b")]);
        let act = Act::Say(Box::new(AgentResponse::new(vec![both])));
        let agent = ActingAgent::new(act).then(Act::say("Done"));
        let server = ResponsesServer::new(AgentState::new(agent.clone()));
        let site = Site::new(|rule, limits| server.router(rule, limits));
        let asked = site.post("/responses", &json!({"input": "Clean up"})).await;
        let asked = asked.json();
        let output = asked["output"].as_array().unwrap().iter();
        let questions = output.filter(|item| item["type"] == "mcp_approval_request");
        let questions = questions.map(|item| item["id"].as_str().unwrap().to_owned());
        Self {
            agent,
            site,
            answer: asked["id"].as_str().unwrap().to_owned(),
            questions: questions.collect(),
        }
    }

    /// Says yes to a question after this answer. The id of the new answer, or nothing when the server refuses it.
    async fn allow(&self, question: usize, after: &str) -> Option<String> {
        let decision = json!([{
            "type": "mcp_approval_response",
            "approval_request_id": self.questions[question],
            "approve": true,
        }]);
        let body = json!({"input": decision, "previous_response_id": after});
        let reply = self.site.post("/responses", &body).await;
        if reply.status == 200 {
            return Some(reply.json()["id"].as_str().unwrap().to_owned());
        }
        reply.error(400);
        None
    }

    /// Which questions the agent got an answer to.
    fn allowed(&self) -> Vec<String> {
        let requests = self.agent.requests();
        let messages = requests.iter().flat_map(|request| &request.input);
        let contents = messages.flat_map(|message| &message.contents);
        let answers = contents.filter_map(Content::as_approval_response);
        answers.map(|answer| answer.id.clone()).collect()
    }
}

/// Two answers go on after the older one. Neither of them, nor what comes after them, can use the question of the other one again.
#[tokio::test]
async fn an_approval_counts_one_time_in_all_branches() {
    let talk = Asking::new().await;
    let first = talk.allow(0, &talk.answer).await.unwrap();
    let second = talk.allow(1, &talk.answer).await.unwrap();

    assert_eq!(talk.allow(0, &second).await, None);
    assert_eq!(talk.allow(1, &first).await, None);
    let body = json!({"input": "And now?", "previous_response_id": second});
    let later = talk.site.post("/responses", &body).await.json();
    assert_eq!(talk.allow(0, later["id"].as_str().unwrap()).await, None);
    assert_eq!(talk.allowed(), ["a", "b"]);
}

/// The usual way: one question after the other.
#[tokio::test]
async fn a_later_answer_can_still_close_an_open_question() {
    let talk = Asking::new().await;
    let first = talk.allow(0, &talk.answer).await.unwrap();
    let second = talk.allow(1, &first).await.unwrap();

    for after in [&talk.answer, &first, &second] {
        for question in [0, 1] {
            assert_eq!(talk.allow(question, after).await, None);
        }
    }
    assert_eq!(talk.allowed(), ["a", "b"]);
}

/// Without the answer that asked, nobody can say if another branch used the question.
#[tokio::test]
async fn a_question_goes_away_with_its_answer() {
    let talk = Asking::new().await;
    let first = talk.allow(0, &talk.answer).await.unwrap();
    let path = format!("/responses/{}", talk.answer);
    assert_eq!(talk.site.send("DELETE", &path, "").await.status, 200);

    assert_eq!(talk.allow(1, &first).await, None);
    assert_eq!(talk.allowed(), ["a"]);
}
