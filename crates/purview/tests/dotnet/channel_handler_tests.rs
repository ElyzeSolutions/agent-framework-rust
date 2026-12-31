use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_core::{AgentContext, AgentInfo, AgentStream, RunRequest};
use agent_framework_purview::{PurviewFailure, PurviewSettings};
use agent_framework_testkit::{HttpReply, Logs, in_time, sensitive_values};

use crate::support::play::pass;
use crate::support::{ACTIVITIES, Answers, Graph, USER, person, settings, upload, warm};

fn limits(running: usize, waiting: usize) -> PurviewSettings {
    let mut settings = settings();
    settings.running_jobs = running;
    settings.waiting_jobs = waiting;
    settings
}

/// No scope is for the application, so each message gives one record in the background. The service never answers the records.
#[tokio::test(start_paused = true)]
async fn queue_job_when_at_capacity_rejects_overflow_and_drains_accepted_jobs_async() {
    let graph = Graph::new(Answers {
        activities: HttpReply::Silent,
        ..Answers::default()
    });
    let processor = graph.processor(&person(USER), limits(1, 0));
    // The first message reads the scopes, and its record stays at the service until its time limit.
    warm(&processor).await;
    let messages = [Message::user("x")];
    upload(&processor, &messages).await.unwrap();

    let error = upload(&processor, &messages).await.unwrap_err();
    assert_eq!(PurviewFailure::of(&error), Some(PurviewFailure::JobLimit));

    processor.shut_down().await;
    assert_eq!(graph.count(ACTIVITIES), 2, "the accepted work is done");
    let error = upload(&processor, &messages).await.unwrap_err();
    assert_eq!(PurviewFailure::of(&error), Some(PurviewFailure::Job));
    assert!(error.to_string().contains("closed"), "{error}");
}

#[tokio::test]
async fn queue_job_without_consumers_rejects_invalid_and_unserviceable_jobs() {
    let graph = Graph::with_scopes(&serde_json::json!([]));
    let cache = std::sync::Arc::new(agent_framework_purview::MemoryCache::new(10_000));
    let filled = graph.processor(&person(USER), settings());
    warm(&filled.with_cache(std::sync::Arc::clone(&cache))).await;

    let processor = graph.processor(&person(USER), limits(0, 10));
    let processor = processor.with_cache(cache);
    let error = upload(&processor, &[Message::user("x")]).await.unwrap_err();
    assert_eq!(PurviewFailure::of(&error), Some(PurviewFailure::Job));
    assert!(error.to_string().contains("No listeners"), "{error}");
    in_time(processor.finish()).await;
    assert_eq!(graph.count(ACTIVITIES), 1);
}

#[tokio::test]
async fn queue_job_when_ignoring_admission_failure_logs_only_when_error_logging_is_enabled() {
    let logs = Logs::start();
    let mut settings = limits(1, 0);
    settings.ignore_failures = true;
    let graph = Graph::new(Answers::default());
    let processor = graph.processor(&person(USER), settings);
    warm(&processor).await;
    processor.shut_down().await;

    let chain = vec![std::sync::Arc::new(processor.agent_middleware()) as _];
    let mut request = RunRequest::new("x");
    request.values = sensitive_values();
    let context = AgentContext::new(AgentInfo::default(), request);
    let mut passed = pass(chain, context, |context: &mut AgentContext| {
        let answer = AgentResponse::new(vec![Message::assistant("y")]);
        context.reply = Some(AgentStream::from_response(answer));
    })
    .await;
    let reply = passed.context.reply.take().unwrap();
    assert_eq!(in_time(reply.finish()).await.unwrap().text(), "y");
    let lines = logs.lines();
    let failed = |line: &str| line.contains("the policy check failed") && line.contains("closed");
    assert_eq!(lines.iter().filter(|(_, line)| failed(line)).count(), 1);
}
