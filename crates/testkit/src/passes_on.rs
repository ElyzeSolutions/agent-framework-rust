//! A check for each type that wraps an agent.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, Error, ErrorKind, Result};
use agent_framework_core::{
    Agent, AgentInfo, AgentSetup, AgentStream, ChatOptions, HistorySetup, HostNote, OwnState,
    OwnerMark, RunRequest, Session, StateId, Tool,
};

use crate::tool;

/// Something that an agent keeps itself.
struct Kept;

impl OwnState for Kept {
    fn owners(&self) -> Vec<OwnerMark> {
        vec![OwnerMark::new()]
    }

    fn agents(&self) -> Vec<Arc<dyn Agent>> {
        Vec::new()
    }
}

/// An agent with an own answer to each question.
struct Known {
    info: AgentInfo,
    state_ids: Vec<StateId>,
    is_yes: bool,
}

impl Agent for Known {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn tools(&self) -> Vec<Tool> {
        vec![tool("inner_tool", &[], |_| "done".to_owned())]
    }

    fn respond(&self, _: RunRequest) -> AgentStream {
        AgentStream::from_response(AgentResponse::default())
    }

    fn session_keys(&self) -> Vec<String> {
        vec!["inner_session".to_owned()]
    }

    fn approval_keys(&self) -> Vec<String> {
        vec!["inner_approval".to_owned()]
    }

    fn provider_keys(&self) -> Vec<String> {
        vec!["inner_provider".to_owned()]
    }

    fn history_keys(&self) -> Vec<String> {
        vec!["inner_history".to_owned()]
    }

    fn state_ids(&self) -> Vec<StateId> {
        self.state_ids.clone()
    }

    fn keeps_state(&self) -> bool {
        self.is_yes
    }

    fn runs_middleware(&self) -> bool {
        self.is_yes
    }

    fn own_state(&self) -> Option<&dyn OwnState> {
        self.is_yes.then_some(&Kept)
    }

    fn setup(&self) -> Option<AgentSetup> {
        self.is_yes.then(|| AgentSetup {
            histories: vec![HistorySetup {
                id: "inner_history".to_owned(),
                ..HistorySetup::default()
            }],
            ..AgentSetup::default()
        })
    }

    fn service_keeps(&self, options: &ChatOptions) -> Option<bool> {
        options.store
    }

    fn note(&self, _: &Session, _: HostNote<'_>) -> Result<()> {
        Err(Error::new(ErrorKind::InvalidValue, "inner_note"))
    }
}

/// Checks that an agent around another one says the same about itself as the inner one. It can add tools and keys of its own.
///
/// `parity check` finds a wrapper that forgets a function. This check finds one that gives another answer. Call it in a test of each type
/// that can wrap any agent.
///
/// # Panics
///
/// The wrapper hides something.
#[track_caller]
pub fn check_passes_on<A: Agent + 'static>(wrap: impl Fn(Arc<dyn Agent>) -> A) {
    for is_yes in [false, true] {
        let info = AgentInfo {
            id: "inner".into(),
            name: Some("Inner".into()),
            description: Some("The inner agent".into()),
        };
        let state_ids: Vec<_> = is_yes.then(StateId::new).into_iter().collect();
        let agent = wrap(Arc::new(Known {
            info: info.clone(),
            state_ids: state_ids.clone(),
            is_yes,
        }));
        assert_eq!(agent.info(), &info, "info");
        let tools = agent.tools();
        let mut tools = tools.iter().map(Tool::name);
        assert!(tools.any(|name| name == "inner_tool"), "tools");
        for (function, keys, expected) in [
            ("session_keys", agent.session_keys(), "inner_session"),
            ("approval_keys", agent.approval_keys(), "inner_approval"),
            ("provider_keys", agent.provider_keys(), "inner_provider"),
            ("history_keys", agent.history_keys(), "inner_history"),
        ] {
            assert!(
                keys.iter().any(|key| key == expected),
                "{function}: {keys:?}"
            );
        }
        let known = agent.state_ids();
        assert!(state_ids.iter().all(|id| known.contains(id)), "state_ids");
        assert_eq!(agent.keeps_state(), is_yes, "keeps_state");
        assert_eq!(agent.runs_middleware(), is_yes, "runs_middleware");
        let owners = agent.own_state().map(|state| state.owners().len());
        assert_eq!(owners, is_yes.then_some(1), "own_state");
        let histories = agent.setup().map(|setup| setup.histories);
        let ids = histories.map(|all| all.into_iter().map(|one| one.id).collect::<Vec<_>>());
        let expected = is_yes.then(|| vec!["inner_history".to_owned()]);
        assert_eq!(ids, expected, "setup");
        // The refusal of the inner agent shows that it heard the note.
        let note = agent.note(&Session::new(), HostNote::Closed(&[]));
        let refusal = note.err().map(|error| error.message().to_owned());
        assert_eq!(refusal.as_deref(), Some("inner_note"), "note");
        for store in [None, Some(false), Some(true)] {
            let options = ChatOptions {
                store,
                ..ChatOptions::default()
            };
            assert_eq!(agent.service_keeps(&options), store, "service_keeps");
        }
    }
}
