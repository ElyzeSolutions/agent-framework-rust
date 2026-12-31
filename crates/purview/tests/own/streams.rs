//! A reader of a stream gets nothing that the check did not see.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponseUpdate, Message, Result};
use agent_framework_core::{AgentContext, AgentInfo, AgentStream, BoxFuture, RunRequest};
use agent_framework_purview::model::Activity;
use agent_framework_purview::{PolicyCheck, PurviewPolicyMiddleware, PurviewSettings, Verdict};
use agent_framework_testkit::in_time;
use futures_util::{FutureExt as _, StreamExt as _};
use tokio::sync::Semaphore;

use crate::support::play::{Passed, pass};

/// Lets the prompt through at once. The check of the answer waits for a place.
struct Slow(Arc<Semaphore>);

impl PolicyCheck for Slow {
    fn check<'a>(
        &'a self,
        _: &'a [&'a Message],
        activity: &'a Activity,
        _: Option<&'a str>,
        _: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Verdict>> {
        Box::pin(async move {
            if *activity == Activity::DOWNLOAD_TEXT {
                self.0.acquire().await.unwrap().forget();
            }
            Ok(Verdict::default())
        })
    }
}

async fn run(places: &Arc<Semaphore>) -> Passed<AgentContext> {
    let check = Slow(Arc::clone(places));
    let middleware = PurviewPolicyMiddleware::new(check, PurviewSettings::new("Test App"));
    let context = AgentContext::new(AgentInfo::default(), RunRequest::new("x"));
    pass(vec![Arc::new(middleware) as _], context, |context| {
        let updates = futures_util::stream::iter(["a", "b"]);
        let updates = updates.map(|text| Ok(AgentResponseUpdate::text_part(text)));
        context.reply = Some(AgentStream::from_updates(updates, |all| {
            agent_framework_core::types::AgentResponse::from_updates(all)
        }));
    })
    .await
}

#[tokio::test]
async fn no_update_comes_before_the_end_of_the_check() {
    let places = Arc::new(Semaphore::new(0));
    let mut stream = run(&places).await.context.reply.take().unwrap();
    assert!(stream.next().now_or_never().is_none());
    places.add_permits(1);
    let first = in_time(stream.next()).await.unwrap().unwrap();
    assert_eq!(first.text(), "ab");
    assert_eq!(in_time(stream.finish()).await.unwrap().text(), "ab");
}

#[tokio::test]
async fn a_reader_who_leaves_during_the_check_stops_it() {
    let places = Arc::new(Semaphore::new(0));
    let mut stream = run(&places).await.context.reply.take().unwrap();
    assert!(stream.next().now_or_never().is_none());
    assert_eq!(Arc::strong_count(&places), 2);
    drop(stream);
    assert_eq!(Arc::strong_count(&places), 1);
}

/// A caller who does not read a stream gets the same answer.
#[tokio::test]
async fn a_caller_who_reads_only_the_answer_waits_too() {
    let places = Arc::new(Semaphore::new(0));
    let stream = run(&places).await.context.reply.take().unwrap();
    let mut answer = Box::pin(stream.finish());
    assert!(answer.as_mut().now_or_never().is_none());
    places.add_permits(1);
    assert_eq!(in_time(answer).await.unwrap().text(), "ab");
}
