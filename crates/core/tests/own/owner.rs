//! To whom something belongs that an agent keeps.

use std::sync::{Arc, Barrier};

use agent_framework_core::{OwnerMark, Session};

#[test]
fn the_first_one_is_the_owner() {
    let mark = [OwnerMark::new()];
    assert!(OwnerMark::claim(&mark, Some("anna")));
    assert!(OwnerMark::claim(&mark, Some("anna")));
    assert!(!OwnerMark::claim(&mark, Some("ben")));
    assert!(!OwnerMark::claim(&mark, None));
    assert!(!format!("{mark:?}").contains("anna"));
}

/// A host without people does not share with a host that knows them.
#[test]
fn nobody_is_an_owner_too() {
    let mark = [OwnerMark::new()];
    assert!(OwnerMark::claim(&mark, None));
    assert!(OwnerMark::claim(&mark, None));
    assert!(!OwnerMark::claim(&mark, Some("anna")));
}

#[test]
fn a_refused_claim_changes_nothing() {
    let (free, taken) = (OwnerMark::new(), OwnerMark::new());
    assert!(OwnerMark::claim(std::slice::from_ref(&taken), Some("anna")));
    assert!(!OwnerMark::claim(&[free.clone(), taken], Some("ben")));
    assert!(OwnerMark::claim(&[free], Some("clara")));
}

/// Two people claim the same parts in another order. One gets all, and the other one nothing.
#[test]
fn two_claims_at_the_same_time_do_not_get_one_half_each() {
    for _ in 0..200 {
        let (one, two) = (OwnerMark::new(), OwnerMark::new());
        let start = Arc::new(Barrier::new(2));
        let claim = |all: [OwnerMark; 2], name: &'static str| {
            let start = Arc::clone(&start);
            std::thread::spawn(move || {
                start.wait();
                OwnerMark::claim(&all, Some(name))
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
    assert!(OwnerMark::claim(&[session.owner().clone()], Some("anna")));
    assert!(!OwnerMark::claim(&[copy.owner().clone()], Some("ben")));
}
