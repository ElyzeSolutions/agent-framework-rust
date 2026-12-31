//! Properties and schemas.

use agent_framework_declarative::{Property, PropertySchema};
use serde_json::{Value as Json, json};

use crate::support::{read, text};

fn property(name: &str, kind: &str) -> Property {
    Property {
        name: text(name),
        kind: text(kind),
        ..Property::default()
    }
}

fn names(properties: &[Property]) -> Vec<&str> {
    let mut names: Vec<_> = properties
        .iter()
        .filter_map(|one| one.name.as_deref())
        .collect();
    names.sort_unstable();
    names
}

fn find<'a>(properties: &'a [Property], name: &str) -> &'a Property {
    let mut all = properties.iter();
    all.find(|one| one.name.as_deref() == Some(name)).unwrap()
}

mod test_property {
    use super::*;

    #[test]
    fn test_property_creation() {
        let property = Property {
            description: text("A test property"),
            required: true,
            default: Some("default_value".into()),
            example: Some("example_value".into()),
            allowed: vec!["val1".into(), "val2".into()],
            ..property("test_prop", "string")
        };
        let schema = PropertySchema {
            properties: vec![property],
            ..PropertySchema::default()
        };
        let expected = json!({
            "type": "object",
            "required": ["test_prop"],
            "properties": {"test_prop": {
                "type": "string",
                "description": "A test property",
                "default": "default_value",
                "example": "example_value",
                "enum": ["val1", "val2"],
            }},
        });
        assert_eq!(Json::Object(schema.to_json_schema()), expected);
    }

    #[test]
    fn test_property_from_dict() {
        let found = read!(Property, {
            "name": "test_prop", "kind": "string", "description": "A test property", "required": true,
        });
        let expected = Property {
            description: text("A test property"),
            required: true,
            ..property("test_prop", "string")
        };
        assert!(found == expected, "{found:?}");
    }

    #[test]
    fn test_property_from_dict_type_maps_to_kind() {
        let found = read!(Property, {
            "name": "test_prop", "type": "string", "description": "A test property", "required": true,
        });
        assert_eq!(
            (found.name, found.kind),
            (text("test_prop"), text("string"))
        );
    }

    #[test]
    fn test_property_from_dict_kind_takes_precedence_over_type() {
        let found = read!(Property, {"name": "test_prop", "type": "integer", "kind": "string"});
        assert_eq!(found.kind, text("string"));
    }

    #[test]
    fn test_property_from_dict_type_dispatches_to_array() {
        let found =
            read!(Property, {"name": "test_array", "type": "array", "items": {"type": "string"}});
        assert_eq!(found.kind, text("array"));
        assert_eq!(found.items.unwrap().kind, text("string"));
    }

    #[test]
    fn test_property_from_dict_type_dispatches_to_object() {
        let found = read!(Property, {
            "name": "test_object", "type": "object", "properties": {"field": {"type": "string"}},
        });
        assert_eq!(found.kind, text("object"));
        assert_eq!(names(&found.properties), ["field"]);
    }
}

mod test_array_property {
    use super::*;

    #[test]
    fn test_array_property_creation() {
        let array = Property {
            items: Some(Box::new(property("item", "string"))),
            required: true,
            ..property("test_array", "array")
        };
        assert_eq!(array.items.unwrap().name, text("item"));
        assert_eq!((array.name, array.required), (text("test_array"), true));
    }

    #[test]
    fn test_array_property_from_dict() {
        let found = read!(Property, {
            "name": "test_array", "kind": "array", "items": {"name": "item", "kind": "string"}, "required": true,
        });
        assert_eq!(
            (found.name, found.kind),
            (text("test_array"), text("array"))
        );
        assert_eq!(found.items.unwrap().name, text("item"));
    }
}

mod test_object_property {
    use super::*;

    #[test]
    fn test_object_property_creation() {
        let object = Property {
            properties: vec![property("prop1", "string"), property("prop2", "integer")],
            required: true,
            ..property("test_object", "object")
        };
        assert_eq!(names(&object.properties), ["prop1", "prop2"]);
        assert_eq!(
            (object.name, object.kind),
            (text("test_object"), text("object"))
        );
    }

    #[test]
    fn test_object_property_from_dict() {
        let found = read!(Property, {
            "name": "test_object",
            "kind": "object",
            "properties": [{"name": "prop1", "kind": "string"}, {"name": "prop2", "kind": "integer"}],
            "required": true,
        });
        assert_eq!(
            (found.name, found.kind),
            (text("test_object"), text("object"))
        );
        assert_eq!(names(&found.properties), ["prop1", "prop2"]);
    }

    #[test]
    fn test_object_property_with_dict_properties() {
        let found = read!(Property, {
            "name": "person",
            "kind": "object",
            "properties": {
                "name": {"kind": "string", "required": true},
                "email": {"kind": "string"},
                "age": {"kind": "integer"},
            },
        });
        assert_eq!(
            (&found.name, &found.kind),
            (&text("person"), &text("object"))
        );
        assert_eq!(names(&found.properties), ["age", "email", "name"]);
        let name = find(&found.properties, "name");
        assert_eq!((&name.kind, name.required), (&text("string"), true));
    }
}

mod test_property_schema {
    use super::*;

    #[test]
    fn test_property_schema_creation() {
        let schema = PropertySchema {
            strict: true,
            properties: vec![property("prop1", "string")],
            ..PropertySchema::default()
        };
        assert!(schema.strict);
        assert_eq!(names(&schema.properties), ["prop1"]);
    }

    #[test]
    fn test_property_schema_from_dict() {
        let schema = read!(PropertySchema, {
            "strict": false, "properties": [{"name": "prop1", "kind": "string"}],
        });
        assert!(!schema.strict);
        assert_eq!(schema.properties, [property("prop1", "string")]);
    }

    #[test]
    fn test_property_schema_with_dict_properties() {
        let schema = read!(PropertySchema, {
            "strict": true,
            "properties": {
                "firstName": {"kind": "string", "description": "First name"},
                "lastName": {"kind": "string", "description": "Last name"},
                "age": {"kind": "integer", "required": true},
            },
        });
        assert!(schema.strict);
        assert_eq!(names(&schema.properties), ["age", "firstName", "lastName"]);
        let age = find(&schema.properties, "age");
        assert_eq!((&age.kind, age.required), (&text("integer"), true));
    }

    #[test]
    fn test_property_schema_with_type_field_produces_correct_json_schema() {
        let schema = read!(PropertySchema, {
            "properties": {
                "language": {"type": "string", "required": true, "description": "The language."},
                "answer": {"type": "string", "required": false, "description": "The answer."},
            },
        });
        let language = find(&schema.properties, "language");
        assert_eq!(language.kind, text("string"));
        let expected = json!({
            "type": "object",
            "required": ["language"],
            "properties": {
                "language": {"type": "string", "description": "The language."},
                "answer": {"type": "string", "description": "The answer."},
            },
        });
        assert_eq!(Json::Object(schema.to_json_schema()), expected);
    }

    fn json_schema(properties: &Json) -> Json {
        let schema = read!(PropertySchema, {"properties": properties});
        schema.to_json_schema()["properties"].clone()
    }

    #[test]
    fn test_property_schema_array_items_kind_renamed_recursively() {
        let found = json_schema(&json!({"issues": {"kind": "array", "items": {"kind": "string"}}}));
        let expected = json!({"issues": {"type": "array", "items": {"type": "string"}}});
        assert_eq!(found, expected);
    }

    #[test]
    fn test_property_schema_nested_object_properties_kind_renamed_recursively() {
        let found = json_schema(&json!({
            "picks": {"kind": "array", "items": {"kind": "object", "properties": {"ref": {"kind": "number"}}}},
        }));
        let expected = json!({
            "type": "object", "properties": {"ref": {"type": "number"}}, "additionalProperties": false,
        });
        assert_eq!(found["picks"]["items"], expected);
    }

    #[test]
    fn test_property_schema_object_nodes_get_additional_properties_false() {
        let found = json_schema(&json!({
            "meta": {
                "kind": "object",
                "properties": {"inner": {"kind": "object", "properties": {"leaf": {"kind": "string"}}}},
            },
        }));
        let meta = &found["meta"];
        assert_eq!(meta["additionalProperties"], false);
        assert_eq!(meta["properties"]["inner"]["additionalProperties"], false);
    }
}
