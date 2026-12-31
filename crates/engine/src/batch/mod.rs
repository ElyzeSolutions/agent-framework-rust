//! The calls of one answer: sort them, run them, and make their results.

mod changed;
pub(crate) mod classify;
pub(crate) mod gates;
mod one_call;
mod progress;
pub(crate) mod result;
mod waves;

use agent_framework_core::types::{Content, Error};

/// What the loop does with one call of a batch.
pub(crate) enum Step {
    /// Runs the call.
    Run(Executable),
    /// Shows this part to the caller. The call does not run.
    Show(Content),
    /// A gate answered the call. It does not run, and it does not count.
    Answered(Box<Answered>),
    /// A result that is there already: from the host, or from before a pause. It is only a part of the batch.
    Known(Content),
    /// The call waits for the others of its batch. The caller sees nothing of it.
    Wait(Content),
}

/// A call that a gate answered.
pub(crate) struct Answered {
    pub(crate) call: Content,
    pub(crate) result: Content,
    pub(crate) is_refused: bool,
    /// The run ends after the batch.
    pub(crate) ends: bool,
}

/// A call that may run. Only [`classify`](classify::classify) and the approvals make one.
pub(crate) struct Executable {
    pub(crate) call: Content,
    /// `None`: no tool has the name of the call.
    pub(crate) tool: Option<agent_framework_core::Tool>,
    /// A person approved exactly these arguments. This is the id of the request.
    pub(crate) approval: Option<String>,
}

/// How one call ended.
pub(crate) struct Ended {
    /// The result, or requests to a person.
    pub(crate) contents: Vec<Content>,
    pub(crate) after: After,
    /// The call counts for the limit of tool calls.
    pub(crate) counts: bool,
}

/// What the loop does after a call.
pub(crate) enum After {
    /// Goes on with the model.
    Next,
    /// Ends the run after this batch. The other calls run to their end.
    End,
    /// Stops the batch and the run now.
    Abort(Error),
}

/// One call of a finished batch. `None`: the call has no end, because the batch stopped.
pub(crate) struct Slot {
    pub(crate) call: Content,
    pub(crate) ended: Option<Ended>,
    /// The tool started and nobody knows its end.
    pub(crate) is_uncertain: bool,
    /// The result was there before the batch.
    pub(crate) is_known: bool,
}

impl Slot {
    /// A call that has no end yet.
    fn waiting(call: Content) -> Self {
        Self {
            call,
            ended: None,
            is_uncertain: false,
            is_known: false,
        }
    }

    /// A call that needs no run.
    pub(crate) fn finished(call: Content, contents: Vec<Content>) -> Self {
        let ended = Ended {
            contents,
            after: After::Next,
            counts: false,
        };
        Self {
            ended: Some(ended),
            ..Self::waiting(call)
        }
    }

    /// A call that a gate answered.
    fn answered(answered: Answered) -> Self {
        let mut slot = Self::finished(answered.call, vec![answered.result]);
        if answered.ends
            && let Some(ended) = &mut slot.ended
        {
            ended.after = After::End;
        }
        slot
    }

    /// A result that was there before the batch.
    pub(crate) fn known(result: Content) -> Self {
        Self {
            is_known: true,
            ..Self::finished(result.clone(), vec![result])
        }
    }
}

/// A finished batch, in the order of the model.
pub(crate) struct Done {
    pub(crate) calls: Vec<Slot>,
    /// Why the batch stopped before its end.
    pub(crate) failure: Option<Error>,
}

impl Done {
    /// The calls that ran and count. A call that only waits does not count.
    pub(crate) fn count_ran(&self) -> u32 {
        let ran = self.ended().filter(|ended| ended.counts).count();
        u32::try_from(ran).unwrap_or(u32::MAX)
    }

    /// True when a tool failed. Many errors in one batch are one failed batch.
    pub(crate) fn has_error(&self) -> bool {
        let mut contents = self.ended().flat_map(|ended| &ended.contents);
        contents.any(|content| {
            let result = content.as_function_result();
            result.is_some_and(|result| result.exception.is_some())
        })
    }

    /// True when a tool or a middleware ends the run.
    pub(crate) fn is_ended(&self) -> bool {
        self.ended().any(|ended| matches!(ended.after, After::End))
    }

    /// The parts of each call.
    pub(crate) fn into_groups(self) -> Vec<Vec<Content>> {
        let ended = self.calls.into_iter().filter_map(|slot| slot.ended);
        ended.map(|ended| ended.contents).collect()
    }

    fn ended(&self) -> impl Iterator<Item = &Ended> {
        self.calls.iter().filter_map(|slot| slot.ended.as_ref())
    }
}
