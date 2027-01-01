use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{AgentStream, RunRequest, StopToken};
use agent_framework_hosting::{
    AgentState, HostError, OpenSession, Owner, RecentSessions, ShelfLimits,
};
use agent_framework_testkit::{Act, ActingAgent, in_time};

fn owner(name: &str) -> Owner {
    Owner::new(name).unwrap()
}

/// One run in the session of a conversation. It gives how many runs the session has seen.
async fn run(state: &AgentState, name: &str, id: &str) -> Result<u64> {
    let stop = StopToken::new();
    let key = state.key(&owner(name), id)?;
    let session = state.open(&key, &stop).await?;
    let agent = state.agent().await?;
    let request = RunRequest::new("hello");
    session
        .run(&*agent, request, &stop, AgentStream::finish)
        .await?;
    Ok(session.session().get("runs")?.unwrap_or_default())
}

#[tokio::test]
async fn the_same_id_of_another_owner_is_another_session() {
    let agent = ActingAgent::saying("ok");
    let state = AgentState::new(agent.clone());

    assert_eq!(run(&state, "ana", "chat").await.unwrap(), 1);
    assert_eq!(run(&state, "ana", "chat").await.unwrap(), 2);
    assert_eq!(run(&state, "ben", "chat").await.unwrap(), 1);

    // A history outside of the agent uses the id of the session.
    let requests = agent.requests();
    let ids = requests
        .iter()
        .map(|run| run.session.as_ref().unwrap().id());
    let ids: Vec<_> = ids.collect();
    assert_eq!(ids[0], ids[1]);
    assert_ne!(ids[0], ids[2]);
}

#[tokio::test]
async fn two_agents_with_one_store_have_their_own_sessions() {
    let store = Arc::new(RecentSessions::default());
    let named =
        |name: &str| ActingAgent::saying("ok").with_info(|info| info.name = Some(name.into()));
    let first = AgentState::new(named("first")).sessions(Arc::<RecentSessions>::clone(&store) as _);
    let second =
        AgentState::new(named("second")).sessions(Arc::<RecentSessions>::clone(&store) as _);

    assert_eq!(run(&first, "ana", "chat").await.unwrap(), 1);
    assert_eq!(run(&second, "ana", "chat").await.unwrap(), 1);
    assert_eq!(store.len(), 2);
}

#[tokio::test]
async fn runs_in_one_conversation_wait_for_each_other() {
    let state = AgentState::new(ActingAgent::saying("ok"));

    let runs = (0..20).map(|_| run(&state, "ana", "chat"));
    in_time(futures_util::future::join_all(runs)).await;

    assert_eq!(run(&state, "ana", "chat").await.unwrap(), 21);
    assert_eq!(state.busy_sessions(), 0);
}

#[tokio::test]
async fn a_failed_run_saves_its_session_too() {
    let error = Error::new(ErrorKind::Agent, "no");
    let agent = ActingAgent::new(Act::Break(Vec::new(), error)).then(Act::say("ok"));
    let state = AgentState::new(agent);

    assert_eq!(
        run(&state, "ana", "chat").await.unwrap_err().message(),
        "no"
    );
    assert_eq!(run(&state, "ana", "chat").await.unwrap(), 2);
}

#[tokio::test]
async fn a_run_that_waits_for_its_turn_can_be_stopped() {
    let state = AgentState::new(ActingAgent::saying("ok"));
    let key = state.key(&owner("ana"), "chat").unwrap();
    let first = state.open(&key, &StopToken::new()).await.unwrap();

    let stop = StopToken::new();
    let second = state.open(&key, &stop);
    let stopper = async { stop.stop("gone") };
    let (second, ()) = in_time(async { tokio::join!(second, stopper) }).await;

    assert_eq!(second.unwrap_err().kind(), ErrorKind::Cancelled);
    drop(first);
    drop(in_time(state.open(&key, &StopToken::new())).await.unwrap());
}

#[tokio::test]
async fn a_known_session_is_not_made_and_can_get_another_key() {
    let state = AgentState::new(ActingAgent::saying("ok"));
    let ana = owner("ana");
    let (old, new) = (state.key(&ana, "a").unwrap(), state.key(&ana, "b").unwrap());
    let stop = StopToken::new();
    assert!(state.open_known(&old, &stop).await.unwrap().is_none());
    assert_eq!(run(&state, "ana", "a").await.unwrap(), 1);

    let mut session = state.open_known(&old, &stop).await.unwrap().unwrap();
    session.keep_as(new);
    session.session().set("runs", 7_u64);
    session.save().await.unwrap();
    drop(session);

    assert_eq!(run(&state, "ana", "a").await.unwrap(), 2);
    assert_eq!(run(&state, "ana", "b").await.unwrap(), 8);
}

#[tokio::test]
async fn the_sessions_in_memory_have_a_limit() {
    let limits = ShelfLimits {
        entries: 3,
        idle: None,
    };
    let store = Arc::new(RecentSessions::new(limits));
    let state = AgentState::new(ActingAgent::saying("ok"))
        .sessions(Arc::<RecentSessions>::clone(&store) as _);

    for at in 0..10 {
        run(&state, "ana", &format!("chat-{at}")).await.unwrap();
    }

    assert_eq!(store.len(), 3);
    assert_eq!(run(&state, "ana", "chat-9").await.unwrap(), 2);
    assert_eq!(run(&state, "ana", "chat-0").await.unwrap(), 1);
}

/// The id of the key belongs to the conversation that the person left. A store in memory can forget the new session, and a history
/// outside of the agent still has the old messages under that id.
#[tokio::test]
async fn a_forgotten_session_does_not_bring_the_old_conversation_back() {
    let limits = ShelfLimits {
        entries: 2,
        idle: None,
    };
    let agent = ActingAgent::saying("ok");
    let state = AgentState::new(agent.clone()).sessions(Arc::new(RecentSessions::new(limits)));
    let ids = || {
        let requests = agent.requests().into_iter();
        let ids = requests.map(|run| run.session.unwrap().id().to_owned());
        ids.collect::<Vec<_>>()
    };
    let key = state.key(&owner("ana"), "chat").unwrap();
    let stop = StopToken::new();
    run(&state, "ana", "chat").await.unwrap();
    state.start_again(&key, &stop).await.unwrap();
    run(&state, "ana", "chat").await.unwrap();
    for at in 0..3 {
        run(&state, "ana", &format!("other-{at}")).await.unwrap();
    }
    assert!(state.open_known(&key, &stop).await.unwrap().is_none());
    assert_eq!(run(&state, "ana", "chat").await.unwrap(), 1);
    let ids = ids();
    let (old, new, last) = (&ids[0], &ids[1], ids.last().unwrap());
    assert_ne!(old, new);
    assert_eq!(new, last);
    assert_eq!(state.session(&key).await.unwrap().id(), new);

    // Another new conversation is another one again.
    state.start_again(&key, &stop).await.unwrap();
    let again = state.session(&key).await.unwrap();
    assert!(again.id() != old && again.id() != new);
}

#[tokio::test]
async fn a_factory_that_failed_is_asked_again() {
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let state = AgentState::from_factory("a", move || {
        let call = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        std::future::ready(if call == 0 {
            Err(Error::new(ErrorKind::Agent, "not yet"))
        } else {
            Ok(ActingAgent::saying("ok"))
        })
    });

    assert!(state.agent().await.is_err());
    assert!(state.agent().await.is_ok());
}

#[tokio::test]
async fn a_branch_is_a_copy_and_many_can_begin_at_the_same_time() {
    let state = AgentState::new(ActingAgent::saying("ok"));
    let ana = owner("ana");
    let key = |id: &str| state.key(&ana, id).unwrap();
    let stop = StopToken::new();
    let nothing = state.open_branch(&key("root"), &key("one"), &stop).await;
    assert!(nothing.unwrap().is_none());
    assert_eq!(run(&state, "ana", "root").await.unwrap(), 1);

    // The first session is busy, and both branches still open.
    let _busy = state.open(&key("root"), &stop).await.unwrap();
    let (root, one, two) = (key("root"), key("one"), key("two"));
    let first = in_time(state.open_branch(&root, &one, &stop)).await;
    let second = in_time(state.open_branch(&root, &two, &stop)).await;
    let (first, second) = (first.unwrap().unwrap(), second.unwrap().unwrap());
    first.session().set("runs", 10_u64);
    first.save().await.unwrap();
    second.save().await.unwrap();
    drop((first, second));

    assert_eq!(run(&state, "ana", "one").await.unwrap(), 11);
    assert_eq!(run(&state, "ana", "two").await.unwrap(), 2);
}

#[tokio::test]
async fn a_forgotten_session_is_not_saved() {
    let state = AgentState::new(ActingAgent::saying("ok"));
    let key = state.key(&owner("ana"), "chat").unwrap();
    let stop = StopToken::new();

    let mut session = state.open(&key, &stop).await.unwrap();
    session.forget();
    let agent = state.agent().await.unwrap();
    let request = RunRequest::new("hello");
    let run = session.run(&*agent, request, &stop, AgentStream::finish);
    run.await.unwrap();
    drop(session);

    assert!(state.open_known(&key, &stop).await.unwrap().is_none());
}

#[tokio::test]
async fn a_session_for_one_run_never_reaches_the_store() {
    let store = Arc::new(RecentSessions::default());
    let agent = ActingAgent::saying("ok");
    let state = AgentState::new(agent.clone()).sessions(Arc::<RecentSessions>::clone(&store) as _);
    let stop = StopToken::new();

    for name in ["ana", "ana", "ben"] {
        let session = state.passing(&owner(name)).unwrap();
        let request = RunRequest::new("hello");
        let run = session.run(&agent, request, &stop, AgentStream::finish);
        run.await.unwrap();
    }

    assert_eq!(store.len(), 0);
    let requests = agent.requests();
    let ids = requests
        .iter()
        .map(|run| run.session.as_ref().unwrap().id().to_owned());
    let ids: std::collections::BTreeSet<_> = ids.collect();
    assert_eq!(ids.len(), 3, "each run has a session of its own");
}

#[test]
fn a_server_can_ask_whether_the_agent_has_a_name() {
    let agent = ActingAgent::saying("ok").with_info(|info| info.name = None);
    assert_eq!(AgentState::new(agent.clone()).given_name(), None);
    let agent = agent.with_info(|info| info.name = Some("a".into()));
    assert_eq!(AgentState::new(agent).given_name(), Some("a"));
}

#[tokio::test]
async fn many_sessions_of_one_person_keep_the_one_of_another() {
    let limits = ShelfLimits {
        entries: 3,
        idle: None,
    };
    let store: Arc<dyn agent_framework_agent::SessionStore> = Arc::new(RecentSessions::new(limits));
    let helper = AgentState::new(ActingAgent::saying("ok")).sessions(Arc::clone(&store));
    assert_eq!(run(&helper, "ben", "chat").await.unwrap(), 1);
    // Another agent with the same store does not make ana another person.
    for agent in ["one", "two"] {
        let agent = ActingAgent::saying("ok").with_info(|info| info.name = Some(agent.into()));
        let state = AgentState::new(agent).sessions(Arc::clone(&store));
        for id in ["1", "2", "3"] {
            run(&state, "ana", id).await.unwrap();
        }
    }
    assert_eq!(run(&helper, "ben", "chat").await.unwrap(), 2);
}

/// The run that made it too large is over, and its tools can have done something. So it ends well, and only the next one is refused.
#[tokio::test]
async fn a_session_that_is_too_large_takes_no_new_run() {
    let store = Arc::new(RecentSessions::default().session_bytes(2000));
    let state = AgentState::new(ActingAgent::saying("ok"))
        .sessions(Arc::<RecentSessions>::clone(&store) as _);
    let key = state.key(&owner("ana"), "long").unwrap();
    assert_eq!(run(&state, "ana", "long").await.unwrap(), 1);
    let stop = StopToken::new();
    let session = state.open(&key, &stop).await.unwrap();
    session.session().set("note", "x".repeat(2000));
    session.save().await.unwrap();
    drop(session);

    let error = run(&state, "ana", "long").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Storage);
    let told = HostError::from_run(&error);
    assert_eq!(told.status, 400);
    assert_eq!(told.code.as_deref(), Some("context_length_exceeded"));
    // A copy is no way around it, and other sessions still work.
    let copy = state.key(&owner("ana"), "copy").unwrap();
    state.open_branch(&key, &copy, &stop).await.unwrap_err();
    assert_eq!(run(&state, "ana", "other").await.unwrap(), 1);
    // The caller can start again.
    state.session_store().delete(&key).await.unwrap();
    assert_eq!(run(&state, "ana", "long").await.unwrap(), 1);
}

/// Opens a session and saves this many bytes in it.
async fn fill(state: &AgentState, name: &str, id: &str, bytes: usize) -> OpenSession {
    let key = state.key(&owner(name), id).unwrap();
    let session = state.open(&key, &StopToken::new()).await.unwrap();
    session.session().set("note", "x".repeat(bytes));
    session.save().await.unwrap();
    session
}

async fn is_known(state: &AgentState, name: &str, id: &str) -> bool {
    let key = state.key(&owner(name), id).unwrap();
    let store = state.session_store();
    store.load(&key).await.unwrap().is_some()
}

fn state_with(store: &Arc<RecentSessions>) -> AgentState {
    AgentState::new(ActingAgent::saying("ok")).sessions(Arc::<RecentSessions>::clone(store) as _)
}

#[tokio::test]
async fn one_person_who_fills_the_store_loses_only_own_sessions() {
    let store = Arc::new(RecentSessions::default().total_bytes(20_000));
    let state = state_with(&store);
    let others: Vec<_> = (0..10).map(|at| format!("person-{at}")).collect();
    for name in &others {
        drop(fill(&state, name, "chat", 500).await);
    }
    for at in 0..20 {
        drop(fill(&state, "ana", &format!("{at}"), 3000).await);
    }

    for name in &others {
        assert!(
            is_known(&state, name, "chat").await,
            "{name} lost a session"
        );
    }
    assert!(is_known(&state, "ana", "19").await);
    assert!(!is_known(&state, "ana", "0").await);
    // It was dropped for room, so its next run starts a new one, without an error.
    assert_eq!(run(&state, "ana", "0").await.unwrap(), 1);
}

#[tokio::test]
async fn many_people_fill_the_store_and_the_oldest_session_goes() {
    let store = Arc::new(RecentSessions::default().total_bytes(20_000));
    let state = state_with(&store);
    for at in 0..50 {
        drop(fill(&state, &format!("person-{at}"), "chat", 3000).await);
    }

    assert!((4..=6).contains(&store.len()), "{} are here", store.len());
    assert!(is_known(&state, "person-49", "chat").await);
    assert!(!is_known(&state, "person-0", "chat").await);
}

#[tokio::test]
async fn a_session_with_a_run_is_never_dropped_for_room() {
    let limits = ShelfLimits {
        entries: 3,
        idle: None,
    };
    let store = Arc::new(RecentSessions::new(limits).total_bytes(10_000));
    let state = state_with(&store);
    drop(fill(&state, "ana", "loaded", 3000).await);
    let key = state.key(&owner("ana"), "loaded").unwrap();
    let loaded = state.open(&key, &StopToken::new()).await.unwrap();
    let saved = fill(&state, "ana", "saved", 3000).await;
    // An agent that keeps the session longer than its run does not keep the place.
    let clone = loaded.session().clone();
    for at in 0..10 {
        drop(fill(&state, "ana", &format!("{at}"), 3000).await);
        drop(fill(&state, "ben", &format!("{at}"), 3000).await);
    }

    assert!(is_known(&state, "ana", "loaded").await);
    assert!(is_known(&state, "ana", "saved").await);
    drop((loaded, saved));
    for at in 0..3 {
        drop(fill(&state, "ana", &format!("new-{at}"), 3000).await);
    }
    assert!(!is_known(&state, "ana", "loaded").await);
    assert!(!is_known(&state, "ana", "saved").await);
    drop(clone);
}

#[tokio::test]
async fn one_session_cannot_be_larger_than_the_whole_store() {
    let store = Arc::new(RecentSessions::default().total_bytes(2000));
    let state = state_with(&store);
    drop(fill(&state, "ben", "chat", 500).await);
    drop(fill(&state, "ana", "long", 3000).await);
    for at in 0..10 {
        drop(fill(&state, "ana", &format!("{at}"), 1000).await);
    }

    // The mark needs no room, so the error stays clear.
    let error = run(&state, "ana", "long").await.unwrap_err();
    assert_eq!(HostError::from_run(&error).status, 400);
    assert!(is_known(&state, "ben", "chat").await);
}
