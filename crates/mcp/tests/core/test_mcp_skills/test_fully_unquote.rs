//! Names that are percent-encoded some times. There is no cache here: the limit keeps the work small.

use super::support::{encode, read_text, server, skill, text};

#[tokio::test]
async fn test_cached_layers_preserve_depth_limit() {
    let address = |depth| format!("skill://unit-converter/{}", encode(depth));
    let fake = server([
        (&address(32), text("found")),
        (&address(33), text("too deep")),
    ]);
    let skill = skill(fake.server());
    for depths in [[32, 33], [33, 32]] {
        for depth in depths {
            let expected = (depth <= 32).then_some("found");
            let found = read_text(&skill, &encode(depth)).await;
            assert_eq!(found.as_deref(), expected, "{depth}");
        }
    }
}
