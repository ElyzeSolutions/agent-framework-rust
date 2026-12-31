use agent_framework_hosting::{Owner, Seats};

fn owner(name: &str) -> Owner {
    Owner::new(name).unwrap()
}

#[test]
fn a_busy_owner_leaves_room_for_others() {
    let seats = Seats::new(2, 3);
    let (ana, ben) = (owner("ana"), owner("ben"));
    let first = seats.take(&ana).unwrap();
    let _second = seats.take(&ana).unwrap();
    assert!(seats.take(&ana).is_none());
    let _third = seats.take(&ben).unwrap();
    // All places are taken.
    assert!(seats.take(&ben).is_none());

    drop(first);
    let clone = seats.clone();
    let _fourth = clone.take(&ben).unwrap();
    assert!(seats.take(&ana).is_none());
    assert_eq!(seats.taken(), 3);
}

#[test]
fn the_places_for_all_are_at_least_the_ones_for_one() {
    let seats = Seats::new(2, 0);
    let ana = owner("ana");
    let taken = [seats.take(&ana), seats.take(&ana), seats.take(&ana)];
    assert_eq!(taken.map(|seat| seat.is_some()), [true, true, false]);
    assert_eq!(seats.taken(), 0);
}
