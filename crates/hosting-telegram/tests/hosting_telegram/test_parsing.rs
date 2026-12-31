use agent_framework_core::types::Error;
use agent_framework_core::{Delivery, RunRequest};
use agent_framework_hosting_telegram::{
    ResolveFileUrl, TelegramFile, telegram_callback_query_id, telegram_chat_id, telegram_command,
    telegram_media_file, telegram_session_id, telegram_to_run,
};
use serde_json::{Value, json};

mod test_telegram_to_run;

/// A private message with these fields.
fn message_update(fields: Value) -> Value {
    let mut update = json!({
        "update_id": 1,
        "message": {
            "message_id": 10,
            "date": 0,
            "chat": {"id": 555, "type": "private"},
            "from": {"id": 777, "is_bot": false, "first_name": "Ada"},
        },
    });
    let Value::Object(fields) = fields else {
        panic!("the fields are an object");
    };
    update["message"].as_object_mut().unwrap().extend(fields);
    update
}

fn says(text: &str) -> Value {
    message_update(json!({"text": text}))
}

mod test_telegram_chat_id {
    use super::*;

    #[test]
    fn test_reads_from_message() {
        assert_eq!(telegram_chat_id(&says("hi")), Some(555));
    }

    #[test]
    fn test_reads_from_edited_message() {
        let update = json!({"update_id": 1, "edited_message": {"chat": {"id": 42}, "text": "hi"}});
        assert_eq!(telegram_chat_id(&update), Some(42));
    }

    #[test]
    fn test_reads_from_callback_query_message() {
        let update = json!({
            "update_id": 1,
            "callback_query": {"id": "cb1", "data": "x", "message": {"chat": {"id": 99}}},
        });
        assert_eq!(telegram_chat_id(&update), Some(99));
    }

    #[test]
    fn test_returns_none_when_absent() {
        assert_eq!(telegram_chat_id(&json!({"update_id": 1})), None);
    }

    #[test]
    fn test_returns_none_for_non_int_chat_id() {
        let update = json!({"update_id": 1, "message": {"chat": {"id": "not-an-int"}}});
        assert_eq!(telegram_chat_id(&update), None);
    }
}

mod test_telegram_session_id {
    use super::*;

    fn id(update: &Value) -> Option<String> {
        telegram_session_id(update, 123)
    }

    #[test]
    fn test_private_chat_uses_bot_and_user_id() {
        assert_eq!(id(&says("hi")).unwrap(), "telegram:123:777");
    }

    #[test]
    fn test_returns_none_when_no_chat_id() {
        assert_eq!(id(&json!({"update_id": 1})), None);
    }

    #[test]
    fn test_private_chat_returns_none_when_no_user_id() {
        let mut update = says("hi");
        update["message"].as_object_mut().unwrap().remove("from");
        assert_eq!(id(&update), None);
    }

    #[test]
    fn test_group_chat_uses_bot_and_chat_id() {
        let mut update = says("hi");
        update["message"]["chat"] = json!({"id": -555, "type": "supergroup"});
        assert_eq!(id(&update).unwrap(), "telegram:123:-555");
    }

    #[test]
    fn test_private_callback_uses_callback_sender() {
        let update = json!({
            "update_id": 1,
            "callback_query": {
                "id": "cb1",
                "from": {"id": 888},
                "message": {"chat": {"id": 555, "type": "private"}},
            },
        });
        assert_eq!(id(&update).unwrap(), "telegram:123:888");
    }
}

mod test_telegram_command {
    use super::*;

    fn command(update: &Value) -> Option<String> {
        telegram_command(update, None)
    }

    #[test]
    fn test_plain_command() {
        assert_eq!(command(&says("/start")).unwrap(), "/start");
    }

    #[test]
    fn test_command_with_args() {
        let update = says("/echo hello world");
        assert_eq!(command(&update).unwrap(), "/echo hello world");
    }

    #[test]
    fn test_bot_suffixed_command_normalizes() {
        assert_eq!(command(&says("/start@mybot")).unwrap(), "/start");
    }

    #[test]
    fn test_bot_suffixed_command_with_args_normalizes() {
        assert_eq!(command(&says("/echo@mybot hello")).unwrap(), "/echo hello");
    }

    #[test]
    fn test_bot_suffixed_command_only_matches_its_target() {
        let update = says("/new@OtherBot");
        assert_eq!(telegram_command(&update, Some("mybot")), None);
        assert_eq!(telegram_command(&update, Some("otherbot")).unwrap(), "/new");
        let plain = says("/new");
        assert_eq!(telegram_command(&plain, Some("mybot")).unwrap(), "/new");
    }

    #[test]
    fn test_edited_message_text() {
        let update =
            json!({"update_id": 1, "edited_message": {"chat": {"id": 1}, "text": "/help"}});
        assert_eq!(command(&update).unwrap(), "/help");
    }

    #[test]
    fn test_media_caption_command_matches_target() {
        for kind in ["message", "edited_message"] {
            let message = json!({"chat": {"id": -1}, "caption": "/new@OtherBot", "photo": []});
            let update = json!({"update_id": 1, kind: message});
            assert_eq!(telegram_command(&update, Some("mybot")), None);
            assert_eq!(telegram_command(&update, Some("otherbot")).unwrap(), "/new");
        }
    }

    #[test]
    fn test_callback_data_takes_precedence_over_media_caption() {
        let update = json!({
            "message": {"caption": "/new@otherbot"},
            "callback_query": {"data": "/help@mybot"},
        });
        assert_eq!(telegram_command(&update, Some("mybot")).unwrap(), "/help");
    }

    #[test]
    fn test_callback_query_data() {
        let query = json!({"id": "cb1", "data": "/confirm@mybot yes"});
        let update = json!({"update_id": 1, "callback_query": query});
        assert_eq!(command(&update).unwrap(), "/confirm yes");
    }

    #[test]
    fn test_non_command_text_returns_none() {
        assert_eq!(command(&says("hello there")), None);
    }

    #[test]
    fn test_missing_text_returns_none() {
        assert_eq!(
            command(&json!({"update_id": 1, "message": {"chat": {"id": 1}}})),
            None
        );
    }

    #[test]
    fn test_no_actionable_source_returns_none() {
        assert_eq!(command(&json!({"update_id": 1})), None);
    }
}

mod test_telegram_callback_query_id {
    use super::*;

    #[test]
    fn test_returns_id() {
        let update = json!({"update_id": 1, "callback_query": {"id": "cb-123", "data": "x"}});
        assert_eq!(telegram_callback_query_id(&update), Some("cb-123"));
    }

    #[test]
    fn test_returns_none_without_callback_query() {
        assert_eq!(telegram_callback_query_id(&says("hi")), None);
    }
}

mod test_telegram_media_file_id {
    use super::*;

    fn is_file(update: &Value, file_id: &str, media_type: &str) {
        let expected = TelegramFile {
            file_id: file_id.to_owned(),
            media_type: media_type.to_owned(),
        };
        assert_eq!(telegram_media_file(update), Some(expected));
    }

    #[test]
    fn test_picks_largest_photo_by_file_size() {
        let update = message_update(json!({"photo": [
            {"file_id": "small", "file_size": 100, "width": 90, "height": 90},
            {"file_id": "large", "file_size": 5000, "width": 800, "height": 600},
            {"file_id": "medium", "file_size": 1000, "width": 320, "height": 240},
        ]}));
        is_file(&update, "large", "image/jpeg");
    }

    #[test]
    fn test_picks_largest_photo_by_area_when_no_file_size() {
        let update = message_update(json!({"photo": [
            {"file_id": "small", "width": 90, "height": 90},
            {"file_id": "large", "width": 800, "height": 600},
        ]}));
        is_file(&update, "large", "image/jpeg");
    }

    #[test]
    fn test_document_uses_declared_mime_type() {
        let file = json!({"file_id": "doc1", "mime_type": "application/pdf"});
        let update = message_update(json!({"document": file}));
        is_file(&update, "doc1", "application/pdf");
    }

    #[test]
    fn test_document_falls_back_to_default_mime_type() {
        let update = message_update(json!({"document": {"file_id": "doc1"}}));
        is_file(&update, "doc1", "application/octet-stream");
    }

    #[test]
    fn test_voice_defaults_to_ogg() {
        let update = message_update(json!({"voice": {"file_id": "v1"}}));
        is_file(&update, "v1", "audio/ogg");
    }

    #[test]
    fn test_audio_defaults_to_mpeg() {
        let update = message_update(json!({"audio": {"file_id": "a1"}}));
        is_file(&update, "a1", "audio/mpeg");
    }

    #[test]
    fn test_video_defaults_to_mp4() {
        let update = message_update(json!({"video": {"file_id": "vi1"}}));
        is_file(&update, "vi1", "video/mp4");
    }

    #[test]
    fn test_accepts_bare_message_object() {
        let file = json!({"file_id": "doc1", "mime_type": "text/plain"});
        is_file(
            &json!({"chat": {"id": 1}, "document": file}),
            "doc1",
            "text/plain",
        );
    }

    #[test]
    fn test_returns_none_without_media() {
        assert_eq!(telegram_media_file(&says("hi")), None);
    }

    #[test]
    fn test_reads_media_from_callback_query_message() {
        let file = json!({"file_id": "doc1", "mime_type": "text/plain"});
        let message = json!({"chat": {"id": 1}, "document": file});
        let query = json!({"id": "cb1", "data": "x", "message": message});
        let update = json!({"update_id": 1, "callback_query": query});
        is_file(&update, "doc1", "text/plain");
    }
}
