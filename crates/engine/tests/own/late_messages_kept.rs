//! A run took a late message and ended before an answer carried it. The next run sends it, and it stands in the conversation once.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{ChatResponse, Content, Error, ErrorKind, Message, Result, Role};
use agent_framework_core::{BoxFuture, ClientInfo, MessageSource, Session, keys};
use agent_framework_engine::{SessionInbox, enqueue_messages, pending_messages};
use agent_framework_testkit::{
    FakeClient, Reply, TestAgent, answer, describe, in_time, partial, reloaded, saved_history, say,
    update,
};
use futures_util::{FutureExt as _, StreamExt as _};

use super::{call, endless, gives, with_conversation};

/// The three ways to keep a conversation.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// The program saves at the end of the run.
    History,
    /// The program saves after each model call.
    EachCall,
    /// The service keeps it.
    Service,
}

const WAYS: [Way; 3] = [Way::History, Way::EachCall, Way::Service];

fn agent(way: Way, client: &FakeClient, session: &Session) -> TestAgent {
    let tools = [gives("work", "ok"), endless("slow").0];
    let mut agent = if way == Way::Service {
        let client = client.clone().with_info(ClientInfo {
            stores_by_default: true,
            ..ClientInfo::default()
        });
        TestAgent::new(&client, &tools)
    } else {
        TestAgent::with_history(client, &tools)
    };
    agent.saves_each_call = way == Way::EachCall;
    agent.late_messages = Some(Arc::new(SessionInbox::new(session)));
    agent
}

fn on(way: Way, response: ChatResponse) -> ChatResponse {
    if way == Way::Service {
        with_conversation(response, "resp_1")
    } else {
        response
    }
}

/// The model starts to speak and never ends.
fn silent() -> Reply {
    Reply::Silent(vec![update(vec![Content::text("so")])])
}

fn waiting(session: &Session) -> Vec<String> {
    let messages = pending_messages(session).unwrap();
    messages.iter().map(Message::text).collect()
}

/// How often each text is in all requests that belong to one conversation: in the last one, or with a service in all that it took.
fn count(client: &FakeClient, way: Way, text: &str) -> usize {
    let requests = client.requests();
    let last = requests.len() - 1;
    let start = if way == Way::Service { 1 } else { last };
    let messages = requests[start..].iter();
    let messages = messages.flat_map(|request| request.messages.visible());
    messages.filter(|message| message.text() == text).count()
}

/// Reads until the model speaks for the `nth` time, and drops the run.
async fn drop_at_text(agent: &TestAgent, session: &Session, nth: usize) {
    let input = vec![Message::user("go")];
    let mut stream = agent.open(session, input).await.unwrap();
    let mut texts = 0;
    while texts < nth {
        let update = in_time(stream.next()).await.unwrap().unwrap();
        texts += usize::from(update.text() == "so");
    }
    assert_eq!(waiting(session), [""; 0], "the run that works has them");
}

#[tokio::test]
async fn a_drop_at_the_first_model_call_loses_no_message() {
    for way in WAYS {
        let session = Session::new();
        enqueue_messages(&session, ["one", "two"].map(Message::user).to_vec()).unwrap();
        let replies = [
            silent(),
            on(way, say("done")).into(),
            on(way, say("later")).into(),
        ];
        let client = FakeClient::new(replies);
        drop_at_text(&agent(way, &client, &session), &session, 1).await;
        let session = reloaded(&session);
        assert_eq!(waiting(&session), ["one", "two"], "{way:?}");

        let next = agent(way, &client, &session);
        let played = next.run(&session, ["go"], true).await;
        assert_eq!(played.response().text(), "one\ntwo\ndone".trim_end());
        let sent = describe(client.requests()[1].messages.visible());
        assert_eq!(sent, ["user:text:go", "user:text:one", "user:text:two"]);
        assert_eq!(waiting(&session), [""; 0]);
        assert!(!session.contains(keys::TAKEN_MESSAGES), "{way:?}");

        let session = reloaded(&session);
        let last = agent(way, &client, &session);
        last.run(&session, ["again"], true).await.end.unwrap();
        for text in ["one", "two"] {
            assert_eq!(count(&client, way, text), 1, "{way:?}");
        }
    }
}

/// The first answer calls no tool, and the run goes on for a message. Then the reader leaves.
#[tokio::test]
async fn a_drop_after_an_answer_without_calls_keeps_what_nobody_has() {
    for way in WAYS {
        let session = Session::new();
        enqueue_messages(&session, "one").unwrap();
        let place = session.clone();
        let first = Reply::decide(move |_| {
            enqueue_messages(&place, "two").unwrap();
            on(way, say("first"))
        });
        let client = FakeClient::new([first, silent(), on(way, say("done")).into()]);
        drop_at_text(&agent(way, &client, &session), &session, 1).await;
        let session = reloaded(&session);
        // The service has the first message, and so has a history that saves each call. The other history has nothing of this run.
        let expected: &[&str] = if way == Way::History {
            &["one", "two"]
        } else {
            &["two"]
        };
        assert_eq!(waiting(&session), expected, "{way:?}");
        let next = agent(way, &client, &session);
        next.run(&session, ["next"], true).await.end.unwrap();
        let sent = client.requests().pop().unwrap();
        let sent: Vec<String> = sent.messages.visible().map(Message::text).collect();
        let is_one = |text: &&String| *text == "one";
        assert_eq!(
            sent.iter().filter(is_one).count(),
            usize::from(way != Way::Service)
        );
        assert_eq!(sent.last().unwrap(), "two");
        assert!(!session.contains(keys::TAKEN_MESSAGES));
    }
}

/// A batch has a record of its own in the session. The message must not be at two places.
#[tokio::test]
async fn a_message_beside_a_batch_comes_once() {
    for way in WAYS {
        for tool in ["slow", "work"] {
            let session = Session::new();
            enqueue_messages(&session, "one").unwrap();
            let calls = answer(vec![call("1", tool)]);
            let client =
                FakeClient::new([on(way, calls).into(), silent(), on(way, say("done")).into()]);
            let first = agent(way, &client, &session);
            let input = vec![Message::user("go")];
            let mut stream = first.open(&session, input).await.unwrap();
            if tool == "slow" {
                in_time(stream.next()).await.unwrap().unwrap();
                assert!(stream.next().now_or_never().is_none());
                assert!(session.contains(keys::OPEN_BATCH));
            } else {
                while in_time(stream.next()).await.unwrap().unwrap().text() != "so" {}
            }
            drop(stream);
            assert!(!session.contains(keys::TAKEN_MESSAGES), "{way:?} {tool}");
            let session = reloaded(&session);
            assert_eq!(waiting(&session), [""; 0]);
            // The fake uses one answer for each request.
            let rest = FakeClient::new([on(way, say("done"))]);
            let next = agent(way, &rest, &session);
            next.run(&session, ["next"], true).await.end.unwrap();
            let sent = rest.requests().pop().unwrap();
            let sent: Vec<String> = sent.messages.visible().map(Message::text).collect();
            let count = sent.iter().filter(|text| *text == "one").count();
            assert_eq!(
                count,
                usize::from(way != Way::Service),
                "{way:?} {tool} {sent:?}"
            );
            if way != Way::Service {
                let history = describe(&saved_history(&session));
                let count = history.iter().filter(|one| *one == "user:text:one").count();
                assert_eq!(count, 1, "{history:?}");
            }
        }
    }
}

/// The model asks for a guarded tool, and the reader leaves with the request. No result and no history has the message then.
#[tokio::test]
async fn a_drop_at_a_pause_loses_no_message() {
    for way in WAYS {
        let session = Session::new();
        enqueue_messages(&session, "one").unwrap();
        let calls = on(way, answer(vec![call("1", "guarded")]));
        let client = FakeClient::new([calls, on(way, say("done"))]);
        let mut agent = agent(way, &client, &session);
        let guarded = gives("guarded", "ok").needs_approval();
        agent.options.tools.push(guarded.clone());
        let input = vec![Message::user("go")];
        let mut stream = agent.open(&session, input).await.unwrap();
        let request = loop {
            let update = in_time(stream.next()).await.unwrap().unwrap();
            let mut parts = update.contents.into_iter();
            if let Some(request) = parts.find(|one| one.as_approval_request().is_some()) {
                break request;
            }
        };
        drop(stream);
        let session = reloaded(&session);
        let expected: &[&str] = if way == Way::History { &["one"] } else { &[] };
        assert_eq!(waiting(&session), expected, "{way:?}");

        let yes = request.to_approval_response(true).unwrap();
        agent.late_messages = None;
        let answer = Message::new(Role::USER, vec![yes]);
        agent.run(&session, [answer], true).await.end.unwrap();
        assert_eq!(guarded.call_count(), 1);
        let count = count(&client, way, "one");
        assert_eq!(count, usize::from(way != Way::Service), "{way:?}");
    }
}

#[tokio::test]
async fn a_run_does_not_take_the_messages_of_a_run_that_still_works() {
    let session = Session::new();
    enqueue_messages(&session, "one").unwrap();
    let client = FakeClient::new([silent()]);
    let first = agent(Way::History, &client, &session);
    let input = vec![Message::user("go")];
    let mut stream = first.open(&session, input).await.unwrap();
    in_time(stream.next()).await.unwrap().unwrap();

    let other = FakeClient::new([say("other"), say("last")]);
    let second = agent(Way::History, &other, &session);
    second.run(&session, ["beside"], true).await.end.unwrap();
    assert_eq!(count(&other, Way::History, "one"), 0);
    drop(stream);
    second.run(&session, ["after"], true).await.end.unwrap();
    assert_eq!(count(&other, Way::History, "one"), 1);
}

/// A failure of the network says nothing about the message. A refusal of the request would come again in each later run.
#[tokio::test]
async fn a_failed_run_keeps_its_messages_unless_the_service_refused_them() {
    for (kind, is_kept) in [
        (ErrorKind::ChatClient, true),
        (ErrorKind::ResponseInvalidated, true),
        (ErrorKind::ChatClientInvalidRequest, false),
        (ErrorKind::ChatClientContentFilter, false),
    ] {
        let session = Session::new();
        enqueue_messages(&session, "one").unwrap();
        let client = FakeClient::default().then(Error::new(kind, "no"));
        let failed = agent(Way::History, &client, &session);
        let error = failed.run(&session, ["go"], true).await.end.unwrap_err();
        assert_eq!(partial(&error).messages[0].text(), "one");
        let expected: &[&str] = if is_kept { &["one"] } else { &[] };
        assert_eq!(waiting(&reloaded(&session)), expected, "{kind:?}");
    }
}

/// A source that is slow to hear that the run has its messages, for example a queue in a database.
#[derive(Default)]
struct Queue {
    waiting: Mutex<HashMap<String, Message>>,
    is_slow: bool,
}

impl MessageSource for Queue {
    fn receive(&self) -> BoxFuture<'_, Result<Vec<(String, Message)>>> {
        let waiting = self.waiting.lock().unwrap().clone();
        Box::pin(std::future::ready(Ok(waiting.into_iter().collect())))
    }

    fn acknowledge<'a>(&'a self, ids: &'a [String]) -> BoxFuture<'a, Result<()>> {
        if self.is_slow {
            return Box::pin(std::future::pending());
        }
        self.waiting
            .lock()
            .unwrap()
            .retain(|id, _| !ids.contains(id));
        Box::pin(std::future::ready(Ok(())))
    }

    fn close(&self) -> BoxFuture<'_, Result<bool>> {
        let is_closed = self.waiting.lock().unwrap().is_empty();
        Box::pin(std::future::ready(Ok(is_closed)))
    }
}

#[tokio::test]
async fn a_drop_before_the_source_heard_of_it_gives_the_message_once() {
    let waiting = HashMap::from([("m1".to_owned(), Message::user("one"))]);
    let session = Session::new();
    let client = FakeClient::new([say("done")]);
    let mut dropped = agent(Way::History, &client, &session);
    dropped.late_messages = Some(Arc::new(Queue {
        waiting: Mutex::new(waiting.clone()),
        is_slow: true,
    }));
    let input = vec![Message::user("go")];
    let mut stream = dropped.open(&session, input).await.unwrap();
    assert!(stream.next().now_or_never().is_none());
    drop(stream);

    let session = reloaded(&session);
    let queue = Arc::new(Queue {
        waiting: Mutex::new(waiting),
        is_slow: false,
    });
    let mut next = agent(Way::History, &client, &session);
    next.late_messages = Some(Arc::<Queue>::clone(&queue));
    next.run(&session, ["go"], true).await.end.unwrap();
    assert_eq!(count(&client, Way::History, "one"), 1);
    assert!(queue.waiting.lock().unwrap().is_empty());
}

/// The next run can have no source at all. The message belongs to the conversation all the same.
#[tokio::test]
async fn many_messages_come_back_in_their_order_without_a_source() {
    let total = 20_000;
    let session = Session::new();
    let texts = (0..total).map(|number| Message::user(format!("text {number}")));
    enqueue_messages(&session, texts.collect::<Vec<_>>()).unwrap();
    let client = FakeClient::new([silent(), say("done").into()]);
    drop_at_text(&agent(Way::EachCall, &client, &session), &session, 1).await;
    let session = reloaded(&session);
    let mut next = agent(Way::EachCall, &client, &session);
    next.late_messages = None;
    let played = next.run(&session, ["go"], true).await;
    played.end.unwrap();
    let sent = client.requests().pop().unwrap();
    let sent: Vec<String> = sent.messages.visible().map(Message::text).collect();
    assert_eq!(sent.len(), total + 1);
    assert_eq!(
        (sent[1].as_str(), sent[total].as_str()),
        ("text 0", "text 19999")
    );
    assert!(!session.contains(keys::TAKEN_MESSAGES));
}
