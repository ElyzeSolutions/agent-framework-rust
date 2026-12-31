//! The tools for a model with keys of the type `ObjectId`.

use agent_framework_core::{Tool, ToolContext};
use agent_framework_vectors::tools::{DeleteTool, GetTool, UpsertTool};
use agent_framework_vectors::{Definition, Field, FieldType, Filter};
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{Document, doc};
use serde_json::{Value, json};

use crate::fixtures::{keep, last, map, object_id, opened, written};
use crate::support::Fake;
use crate::support::tables::Table as Documents;

async fn call(tool: &Tool, arguments: Value) -> Value {
    let contents = tool.invoke(map(arguments), ToolContext::default());
    let contents = contents.await.unwrap();
    serde_json::from_str(contents[0].as_text().unwrap()).unwrap()
}

fn deleted(fake: &Fake) -> Document {
    let command = last(fake, "delete");
    let deletes = command.get_array("deletes").unwrap();
    let delete = deletes[0].as_document().unwrap();
    delete.get_document("q").unwrap().clone()
}

#[tokio::test]
async fn test_object_id_keys_round_trip_through_crud_tools() {
    let definition = Definition::new([
        Field::key("id", object_id()).auto_generated(),
        Field::data("text", FieldType::Text),
    ]);
    let (fake, table) = opened("tool_objects", definition.unwrap()).await;
    let upsert = UpsertTool::new(&table).options(keep()).build().unwrap();
    let get = GetTool::new(&table).build().unwrap();
    let delete = DeleteTool::new(&table).build().unwrap();

    let schema = &upsert.spec().parameters["properties"]["records"]["items"];
    let key = json!({ "type": "string", "pattern": "^[0-9a-fA-F]{24}$" });
    assert_eq!(schema["properties"]["id"], key);
    assert_eq!(schema["required"], json!(["text"]));
    for tool in [&get, &delete] {
        assert_eq!(
            tool.spec().parameters["properties"]["keys"]["items"],
            key,
            "{}",
            tool.name()
        );
    }

    let upserted = call(&upsert, json!({ "records": [{ "text": "hello" }] })).await;
    let id = written(&fake)[0].get_object_id("_id").unwrap();
    assert_eq!(upserted, json!({ "keys": [id.to_hex()] }));

    let keys = json!({ "keys": [id.to_hex()] });
    let read = call(&get, keys.clone()).await;
    let expected = json!({ "records": [{ "id": id.to_hex(), "text": "hello" }] });
    assert_eq!(read, expected);
    let by_key = doc! { "_id": { "$in": [id] } };
    let find = last(&fake, "find");
    assert_eq!(*find.get_document("filter").unwrap(), by_key);

    call(&delete, keys).await;
    assert_eq!(deleted(&fake), by_key);
}

#[tokio::test]
async fn test_filtered_delete_tool_preserves_object_id_keys() {
    for has_match in [true, false] {
        let definition = Definition::new([
            Field::key("id", object_id()),
            Field::data("tenant", FieldType::Text)
                .stored_as("tenant_id")
                .indexed(),
        ]);
        let (fake, table) = opened("scoped_tool_objects", definition.unwrap()).await;
        let (key, other) = (ObjectId::new(), ObjectId::new());
        let mut documents = vec![doc! { "_id": other, "tenant_id": "tenant-b" }];
        if has_match {
            documents.push(doc! { "_id": key, "tenant_id": "tenant-a" });
        }
        let known = Documents {
            documents,
            ..Documents::default()
        };
        fake.change(|tables| {
            tables.all.insert("scoped_tool_objects".to_owned(), known);
        });
        let delete = DeleteTool::new(&table).filter(Filter::eq("tenant", "tenant-a"));
        let delete = delete.build().unwrap();
        let keys = json!({ "keys": [key.to_hex(), other.to_hex()] });
        let result = call(&delete, keys).await;

        let tenant = doc! {
            "$and": [
                { "$eq": [{ "$type": "$tenant_id" }, "string"] },
                { "$eq": ["$tenant_id", { "$literal": "tenant-a" }] },
            ]
        };
        let by_key = doc! {
            "$and": [
                { "$eq": [{ "$type": "$_id" }, "objectId"] },
                { "$in": ["$_id", { "$literal": [key, other] }] },
            ]
        };
        let find = last(&fake, "find");
        let expected = doc! { "$expr": { "$and": [tenant, by_key] } };
        assert_eq!(*find.get_document("filter").unwrap(), expected);
        if has_match {
            assert_eq!(deleted(&fake), doc! { "_id": { "$in": [key] } });
            assert_eq!(result, json!({ "processed_keys": [key.to_hex()] }));
        } else {
            assert_eq!(fake.commands("delete").len(), 0);
            assert_eq!(result, json!({ "processed_keys": [] }));
        }
    }
}
