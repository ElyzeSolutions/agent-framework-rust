//! An inner workflow that checks an address, and an outer one that answers its questions.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_workflows::{
    Context, DataType, Executor, Memory, SubWorkflow, SubWorkflowRequest, SubWorkflowResponse,
    Workflow, WorkflowBuilder, WorkflowData,
};
use serde::{Deserialize, Serialize};

use crate::logs::logs_during;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Email {
    pub email: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Domain {
    pub domain: String,
    pub email: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    pub email: String,
    pub is_valid: bool,
    pub reason: String,
}

impl WorkflowData for Email {
    fn data_type() -> DataType {
        DataType::named("email")
    }
}

impl WorkflowData for Domain {
    fn data_type() -> DataType {
        DataType::named("domain")
    }
}

impl WorkflowData for Verdict {
    fn data_type() -> DataType {
        DataType::named("verdict")
    }
}

fn verdict(email: String, is_valid: bool, reason: &str) -> Verdict {
    let reason = reason.to_owned();
    Verdict {
        email,
        is_valid,
        reason,
    }
}

/// Checks the form of an address, then asks if its domain is good.
pub fn email_workflow() -> Workflow {
    let form = |Email { email }: Email, ctx: Context<Domain, Verdict>| async move {
        match email.split_once('@') {
            Some((_, domain)) => {
                let domain = domain.to_owned();
                ctx.send(Domain { domain, email });
            }
            None => ctx.output(verdict(email, false, "Invalid email format")),
        }
        Ok(())
    };
    let form = Executor::function("email_format_validator", form).unwrap();
    let ask = |domain: Domain, ctx: Context<(), Verdict>| async move {
        ctx.ask::<Domain, bool>(domain);
        Ok(())
    };
    let answer = |asked: Domain, good: bool, ctx: Context<(), Verdict>| async move {
        let reason = if good {
            "Domain approved"
        } else {
            "Domain not approved"
        };
        ctx.output(verdict(asked.email, good, reason));
        Ok(())
    };
    let domain = Executor::builder("email_domain_validator");
    let domain = domain.on(ask).on_answer(answer).build().unwrap();
    let build = WorkflowBuilder::new(&form).edge(&form, &domain);
    build.build().unwrap()
}

type Waiting = Memory<HashMap<String, SubWorkflowRequest>>;
type Rule = dyn Fn(&SubWorkflowRequest, &Domain) -> Option<bool> + Send + Sync;

/// The outer workflow: one executor that starts the checks and answers by a rule. Without an answer it asks the outside.
struct Parent {
    results: Memory<Vec<Verdict>>,
    workflow: Workflow,
}

impl Parent {
    /// Each name is an inner workflow.
    fn new(names: &[&str], rule: Arc<Rule>) -> Self {
        let (results, waiting) = (Memory::new(Vec::new()), Waiting::new(HashMap::new()));
        let collected = results.clone();
        let asked = waiting.clone();
        let start = |emails: Vec<Start>, ctx: Context<Email>| async move {
            for Start { target, email } in emails {
                match target {
                    Some(target) => ctx.send_to(target, Email { email }),
                    None => ctx.send(Email { email }),
                }
            }
            Ok(())
        };
        let request = move |request: SubWorkflowRequest, ctx: Context<SubWorkflowResponse>| {
            let known = request
                .question::<Domain>()
                .map(|domain| (rule(&request, &domain), domain));
            let waiting = waiting.clone();
            async move {
                let (answer, domain) = known.ok_or("Unexpected request type")?;
                if let Some(answer) = answer {
                    ctx.send_to(&request.executor_id, request.answer(answer)?);
                } else {
                    let key = domain.email.clone();
                    waiting.with(|waiting| waiting.insert(key, request));
                    ctx.ask::<Domain, bool>(domain);
                }
                Ok(())
            }
        };
        let answer = move |domain: Domain, good: bool, ctx: Context<SubWorkflowResponse>| {
            let request = asked.with(|waiting| waiting.remove(&domain.email));
            async move {
                let request = request.ok_or("No pending request for this answer")?;
                ctx.send_to(&request.executor_id, request.answer(good)?);
                Ok(())
            }
        };
        let collect = move |result: Verdict, _: Context| {
            collected.with(|results| results.push(result));
            async { Ok(()) }
        };
        let parent = Executor::builder("parent")
            .on(start)
            .on(request)
            .on_answer(answer)
            .on(collect)
            .build()
            .unwrap();
        let mut build = WorkflowBuilder::new(&parent);
        for name in names {
            let inner = SubWorkflow::new(*name, &email_workflow()).build().unwrap();
            build = build.edge(&parent, &inner).edge(&inner, &parent);
        }
        let workflow = build.build().unwrap();
        Self { results, workflow }
    }

    /// Starts the checks, and gives the ids of the requests to the outside by their domains.
    async fn check(&self, emails: &[&str]) -> Result<BTreeMap<String, String>> {
        let emails = emails.iter().map(|one| start(None, one)).collect();
        self.start(emails).await
    }

    async fn start(&self, emails: Vec<Start>) -> Result<BTreeMap<String, String>> {
        let result = self.workflow.run(emails).await?;
        let requests = result.requests().into_iter().map(|request| {
            let domain = request.data.get::<Domain>().unwrap().domain;
            (domain, request.request_id.clone())
        });
        Ok(requests.collect())
    }

    /// The results until now. The next call gives only newer ones.
    fn take(&self) -> Vec<Verdict> {
        self.results.with(std::mem::take)
    }
}

fn ask_always() -> Arc<Rule> {
    Arc::new(|_, _| None)
}

/// An address, and the inner workflow that checks it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Start {
    target: Option<String>,
    email: String,
}

fn start(target: Option<&str>, email: &str) -> Start {
    let target = target.map(str::to_owned);
    let email = email.to_owned();
    Start { target, email }
}

impl WorkflowData for Start {
    fn data_type() -> DataType {
        DataType::named("start")
    }
}

#[tokio::test]
async fn test_basic_sub_workflow() {
    let parent = Parent::new(&["email_validation_workflow"], ask_always());
    let asked = parent.check(&["test@example.com"]).await.unwrap();
    assert_eq!(asked.keys().collect::<Vec<_>>(), ["example.com"]);
    let run = parent.workflow.resume().answer(&asked["example.com"], true);
    run.await.unwrap();
    let wanted = verdict("test@example.com".to_owned(), true, "Domain approved");
    assert_eq!(parent.take(), [wanted]);
}

#[tokio::test]
async fn test_sub_workflow_with_interception() {
    let known = ["example.com", "internal.org"];
    let rule: Arc<Rule> = Arc::new(move |_, domain| {
        let known = known.contains(&domain.domain.as_str());
        known.then_some(true)
    });
    let parent = Parent::new(&["email_workflow"], rule);

    assert_eq!(parent.check(&["user@example.com"]).await.unwrap().len(), 0);
    let results = parent.take();
    assert_eq!(results[0].email, "user@example.com");
    assert!(results[0].is_valid);

    let asked = parent.check(&["user@unknown.com"]).await.unwrap();
    assert_eq!(asked.keys().collect::<Vec<_>>(), ["unknown.com"]);
    let run = parent
        .workflow
        .resume()
        .answer(&asked["unknown.com"], false);
    run.await.unwrap();
    let results = parent.take();
    assert_eq!(results[0].email, "user@unknown.com");
    assert!(!results[0].is_valid);

    assert_eq!(parent.check(&["user@internal.org"]).await.unwrap().len(), 0);
    assert!(parent.take()[0].is_valid);
}

#[tokio::test]
async fn test_workflow_scoped_interception() {
    let rule: Arc<Rule> = Arc::new(|request, domain| {
        let good = match request.executor_id.as_str() {
            "workflow_a" => domain.domain == "strict.com",
            "workflow_b" => domain.domain == "random.com",
            _ => false,
        };
        good.then_some(true)
    });
    let parent = Parent::new(&["workflow_a", "workflow_b"], rule);
    let emails = vec![
        start(Some("workflow_a"), "user@strict.com"),
        start(Some("workflow_b"), "user@random.com"),
    ];
    assert_eq!(parent.start(emails).await.unwrap().len(), 0);
    let mut results = parent.take();
    results.sort_by(|one, other| one.email.cmp(&other.email));
    let emails: Vec<_> = results.iter().map(|one| one.email.as_str()).collect();
    assert_eq!(emails, ["user@random.com", "user@strict.com"]);
    assert!(results.iter().all(|one| one.is_valid));
}

#[tokio::test]
async fn test_concurrent_sub_workflow_execution() {
    let parent = Parent::new(&["email_workflow"], ask_always());
    let emails: Vec<String> = (1..=5).map(|i| format!("user{i}@domain{i}.com")).collect();
    let texts: Vec<&str> = emails.iter().map(String::as_str).collect();
    let asked = parent.check(&texts).await.unwrap();
    let domains: Vec<String> = (1..=5).map(|i| format!("domain{i}.com")).collect();
    assert_eq!(asked.keys().cloned().collect::<Vec<_>>(), domains);
    let run = asked.values().fold(parent.workflow.resume(), |run, id| {
        run.answer(id.as_str(), true)
    });
    run.await.unwrap();
    let mut results = parent.take();
    results.sort_by(|one, other| one.email.cmp(&other.email));
    let wanted = emails
        .into_iter()
        .map(|email| verdict(email, true, "Domain approved"));
    assert_eq!(results, wanted.collect::<Vec<_>>());
}

#[tokio::test]
async fn test_sub_workflow_warns_on_overlapping_execution() {
    let parent = Parent::new(&["email_workflow"], ask_always());
    let (asked, logs) = logs_during(parent.check(&["a@domain1.com", "b@domain2.com"])).await;
    assert_eq!(asked.unwrap().len(), 2);
    let overlaps = logs.iter().filter(|line| {
        line.starts_with("WARN") && line.contains("new input message while its sub-workflow")
    });
    assert_eq!(overlaps.count(), 1, "{logs:?}");
}
