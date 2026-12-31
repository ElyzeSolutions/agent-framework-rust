//! A reader in another program.

use agent_framework_blocks::{Answer, Changes, Since, State};
use serde_json::{Value, json};

/// It knows only the JSON that it got.
#[derive(Clone, Default)]
pub struct Reader {
    pub last: u64,
    pub parts: Vec<Value>,
    pub events: Vec<String>,
}

impl Reader {
    fn event(&mut self, event: &impl serde::Serialize) -> Value {
        let text = serde_json::to_string(event).expect("JSON");
        assert!(
            text.encode_utf16().count() < 65_536 - 500,
            "one event is too long"
        );
        let value = serde_json::from_str(&text).expect("JSON");
        self.events.push(text);
        value
    }

    fn block(&mut self, number: &Value) -> &mut Value {
        let blocks = self
            .parts
            .iter_mut()
            .flat_map(|part| part["blocks"].as_array_mut().expect("blocks"));
        blocks
            .into_iter()
            .find(|block| block["block"] == *number)
            .expect("a block that the reader has")
    }

    pub fn change(&mut self, changes: &Changes) {
        let changes = self.event(changes);
        assert_eq!(changes["first"], self.last + 1, "no change is missing");
        self.last = changes["last"].as_u64().expect("a number");
        for op in changes["ops"].as_array().expect("operations") {
            match op["op"].as_str().expect("a name") {
                "part" => match self.parts.get_mut(number(&op["part"])) {
                    Some(part) => part["phase"] = op["phase"].clone(),
                    None => self.parts.push(json!({
                        "kind": "text", "part": op["part"], "phase": op["phase"], "blocks": [],
                    })),
                },
                "open" => {
                    let mut block = op.clone();
                    let fields = block.as_object_mut().expect("an object");
                    fields.remove("op");
                    let part = number(&fields.remove("part").expect("a part"));
                    fields.insert("text".to_owned(), "".into());
                    self.parts[part]["blocks"]
                        .as_array_mut()
                        .expect("blocks")
                        .push(block);
                }
                "text" => {
                    let block = self.block(&op["block"]);
                    let text = block["text"].as_str().expect("a text").to_owned();
                    block["text"] = (text + op["text"].as_str().expect("a text")).into();
                }
                "close" => {
                    let block = self.block(&op["block"]);
                    for name in ["end", "defines", "valid"] {
                        if let Some(value) = op.get(name) {
                            block[name] = value.clone();
                        }
                    }
                }
                "withdraw" => {
                    for part in &mut self.parts {
                        let blocks = part["blocks"].as_array_mut().expect("blocks");
                        blocks.retain(|block| block["block"].as_u64() < op["block"].as_u64());
                    }
                }
                other => panic!("unknown operation {other}"),
            }
        }
    }

    /// Takes the full state, in all its pieces.
    pub fn start(&mut self, state: &[State]) {
        self.parts.clear();
        for (number, piece) in state.iter().enumerate() {
            let piece = self.event(piece);
            assert_eq!(
                (&piece["piece"], &piece["pieces"]),
                (&json!(number), &json!(state.len()))
            );
            self.last = piece["last"].as_u64().expect("a number");
            for part in piece["parts"].as_array().expect("parts") {
                let Some(known) = self
                    .parts
                    .iter_mut()
                    .find(|known| known["part"] == part["part"])
                else {
                    self.parts.push(part.clone());
                    continue;
                };
                let known = known["blocks"].as_array_mut().expect("blocks");
                for block in part["blocks"].as_array().expect("blocks") {
                    match known
                        .last_mut()
                        .filter(|last| last["block"] == block["block"])
                    {
                        Some(last) => {
                            let text = last["text"].as_str().expect("a text").to_owned();
                            let mut joined = block.clone();
                            joined["text"] =
                                (text + block["text"].as_str().expect("a text")).into();
                            *last = joined;
                        }
                        None => known.push(block.clone()),
                    }
                }
            }
        }
    }

    /// Reads until nothing is new. Gives the number of events.
    pub fn read(&mut self, answer: &Answer) -> usize {
        for count in 0.. {
            match answer.changes_since(self.last) {
                Since::Changes(changes) => self.change(&changes),
                Since::Everything => self.start(&answer.state()),
                _ => return count,
            }
        }
        unreachable!("an answer has an end")
    }

    pub fn check(&self, answer: &Answer) {
        let mut new = Self::default();
        new.start(&answer.state());
        assert_eq!(self.last, answer.last());
        assert_eq!(self.parts, new.parts);
    }
}

fn number(value: &Value) -> usize {
    value
        .as_u64()
        .and_then(|number| usize::try_from(number).ok())
        .expect("a number")
}
