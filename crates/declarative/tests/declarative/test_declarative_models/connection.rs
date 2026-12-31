//! Connections.

use agent_framework_declarative::{ConnectionDefinition, ConnectionKind};

use crate::support::{read, text};

fn connection(kind: ConnectionKind) -> ConnectionDefinition {
    ConnectionDefinition {
        kind,
        ..ConnectionDefinition::default()
    }
}

mod test_connection {
    use super::*;

    #[test]
    fn test_connection_creation() {
        let connection = connection(ConnectionKind::Other("base".to_owned()));
        assert_eq!(connection.kind.name(), "base");
    }

    #[test]
    fn test_connection_from_dict() {
        let connection = read!(ConnectionDefinition, {"kind": "base"});
        assert_eq!(connection.kind.name(), "base");
    }
}

mod test_reference_connection {
    use super::*;

    fn expected() -> ConnectionDefinition {
        connection(ConnectionKind::Reference {
            name: text("my-connection"),
            target: text("target-connection"),
        })
    }

    #[test]
    fn test_reference_connection_creation() {
        assert_eq!(expected().kind.name(), "reference");
    }

    #[test]
    fn test_reference_connection_from_dict() {
        let found = read!(ConnectionDefinition, {
            "kind": "reference", "name": "my-connection", "target": "target-connection",
        });
        assert_eq!(found, expected());
    }
}

mod test_remote_connection {
    use super::*;

    #[test]
    fn test_remote_connection_creation() {
        let remote = ConnectionKind::Remote {
            name: text("my-remote"),
            endpoint: text("https://api.example.com"),
        };
        assert_eq!(remote.name(), "remote");
        assert_eq!(remote.endpoint(), Some("https://api.example.com"));
    }

    #[test]
    fn test_remote_connection_from_dict() {
        let found =
            read!(ConnectionDefinition, {"kind": "remote", "endpoint": "https://api.example.com"});
        let expected = ConnectionKind::Remote {
            name: None,
            endpoint: text("https://api.example.com"),
        };
        assert_eq!(found, connection(expected));
    }
}

mod test_api_key_connection {
    use super::*;

    fn expected() -> ConnectionDefinition {
        connection(ConnectionKind::ApiKey {
            endpoint: text("https://api.example.com"),
            key: Some("secret-key".into()),
        })
    }

    #[test]
    fn test_api_key_connection_creation() {
        let kind = expected().kind;
        assert_eq!(kind.name(), "key");
        assert_eq!(kind.endpoint(), Some("https://api.example.com"));
    }

    #[test]
    fn test_api_key_connection_from_dict() {
        let found = read!(ConnectionDefinition, {
            "kind": "key", "apiKey": "secret-key", "endpoint": "https://api.example.com",
        });
        assert_eq!(found, expected());
    }
}

mod test_anonymous_connection {
    use super::*;

    fn expected() -> ConnectionDefinition {
        connection(ConnectionKind::Anonymous {
            endpoint: text("https://api.example.com"),
        })
    }

    #[test]
    fn test_anonymous_connection_creation() {
        assert_eq!(expected().kind.name(), "anonymous");
        assert_eq!(expected().kind.endpoint(), Some("https://api.example.com"));
    }

    #[test]
    fn test_anonymous_connection_from_dict() {
        let found = read!(ConnectionDefinition, {
            "kind": "anonymous", "endpoint": "https://api.example.com",
        });
        assert_eq!(found, expected());
    }
}
