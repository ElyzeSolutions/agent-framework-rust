//! Numbers that a smaller type cannot hold.

use agent_framework_core::embedding::Vector;

#[test]
fn a_finite_number_does_not_become_infinite() {
    for number in [1e40, -1e300] {
        assert_eq!(Vector::F64(vec![1.0, number]).to_f32(), None);
    }
    // Digits can get lost, and an infinite number was one before.
    let vector = Vector::F64(vec![f64::from(f32::MAX), 1e-60, f64::INFINITY]);
    let expected = vec![f32::MAX, 0.0, f32::INFINITY];
    assert_eq!(vector.to_f32(), Some(expected));
}
