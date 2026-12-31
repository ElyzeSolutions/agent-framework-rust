//! To whom something belongs that an agent keeps.

use std::sync::{Arc, Barrier};

use agent_framework_core::{Owner, Session};

#[test]
fn the_first_one_is_the_owner() {
    let mark = [Owner::new()];
    assert!(Owner::claim(&mark, Some("anna")));
    assert!(Owner::claim(&mark, Some("anna")));
    assert!(!Owner::claim(&mark, Some("ben")));
    assert!(!Owner::claim(&mark, None));
    assert!(!format!("{mark:?}").contains("anna"));
}

/// A host without people does not share with a host that knows them.
#[test]
fn nobody_is_an_owner_too() {
    let mark = [Owner::new()];
    assert!(Owner::claim(&mark, None));
    assert!(Owner::claim(&mark, None));
    assert!(!Owner::claim(&mark, Some("anna")));
}

#[test]
fn a_refused_claim_changes_nothing() {
    let (free, taken) = (Owner::new(), Owner::new());
    assert!(Owner::claim(std::slice::from_ref(&taken), Some("anna")));
    assert!(!Owner::claim(&[free.clone(), taken], Some("ben")));
    assert!(Owner::claim(&[free], Some("clara")));
}

/// Two people claim the same parts in another order. One gets all, and the other one nothing.
#[test]
fn two_claims_at_the_same_time_do_not_get_one_half_each() {
    for _ in 0..200 {
        let (one, two) = (Owner::new(), Owner::new());
        let start = Arc::new(Barrier::new(2));
        let claim = |all: [Owner; 2], name: &'static str| {
            let start = Arc::clone(&start);
            std::thread::spawn(move || {
                start.wait();
                Owner::claim(&all, Some(name))
            })
        };
        let anna = claim([one.clone(), two.clone()], "anna");
        let ben = claim([two, one], "ben");
        assert_ne!(anna.join().unwrap(), ben.join().unwrap());
    }
}

#[test]
fn all_copies_of_a_session_have_one_owner() {
    let session = Session::new();
    let copy = session.clone();
    assert!(Owner::claim(&[session.owner().clone()], Some("anna")));
    assert!(!Owner::claim(&[copy.owner().clone()], Some("ben")));
}
