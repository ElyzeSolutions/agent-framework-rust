//! Work in the background at the service of the model.

mod answers;
mod errors;
mod recovery;
mod talks;
mod tools;

pub(in crate::test_responses) use crate::support::works::{
    CLAIM, COMMITTED, ID, TALK, THREAD, TOKEN, WORK, Work, assert_done, assert_failed, at_once,
    begun, is_first, keep_thread, later, lose, reason, say, session, start, texts, token, usage,
};
