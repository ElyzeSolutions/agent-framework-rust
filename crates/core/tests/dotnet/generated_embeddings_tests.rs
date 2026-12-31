use agent_framework_core::embedding::Vector;
use agent_framework_core::embedding::{Embedding, Embeddings};

#[test]
fn add_range() {
    let mut embeddings: Embeddings = [[1.0_f32]].into_iter().collect();
    embeddings.extend([Embedding::new([2.0_f32]), Embedding::new([3.0_f32])]);
    let vectors: Vec<_> = embeddings.iter().map(|one| one.vector.clone()).collect();
    assert_eq!(vectors, [[1.0_f32], [2.0], [3.0]].map(Vector::from));
}
