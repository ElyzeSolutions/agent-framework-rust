use agent_framework_media::files::FileOptions;

use crate::support::extra;

#[test]
fn json_serialization_roundtrips() {
    let options = FileOptions {
        scope: Some("container-123".to_owned()),
        purpose: Some("assistants".to_owned()),
        limit: Some(50),
        extra: extra(),
        ..FileOptions::default()
    };
    let json = serde_json::to_string(&options).unwrap();
    let again: FileOptions = serde_json::from_str(&json).unwrap();
    assert_eq!(again.scope, options.scope);
    assert_eq!(again.purpose, options.purpose);
    assert_eq!(again.limit, options.limit);
    assert_eq!(again.extra, options.extra);
}
