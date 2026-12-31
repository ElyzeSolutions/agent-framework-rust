//! One streamed answer of the Responses API: the parser of its events, and all of its updates.

use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, Result};
use agent_framework_core::{confirm_end, is_local_call};

use super::AnswerContext;
use super::collector::Collector;
use super::errors::Interrupted;
use super::json::RawJson;
use super::parser::Parser;
use super::stream::{End, ReadEvents};

pub(super) struct Reading {
    parser: Parser,
    collector: Collector,
}

impl Reading {
    pub(super) fn new(context: AnswerContext) -> Self {
        Self {
            parser: Parser::new(context),
            collector: Collector::default(),
        }
    }
}

impl ReadEvents for Reading {
    type Update = ChatResponseUpdate;
    type Answer = ChatResponse;

    fn read(&mut self, json: &RawJson, name: &str) -> Result<Option<ChatResponseUpdate>> {
        let update = self.parser.read(json, name)?;
        self.collector.add(&update)?;
        Ok(Some(update))
    }

    fn end(&self) -> End {
        self.parser.end()
    }

    fn interrupted(&self) -> Interrupted {
        self.parser.interrupted()
    }

    fn finish(self) -> Result<ChatResponse> {
        let response = self.collector.finish(&self.parser.addresses)?;
        let mut contents = response.messages.iter().flat_map(|it| &it.contents);
        if contents.any(is_local_call) {
            confirm_end(self.parser.end_reason.as_ref(), false)?;
        }
        Ok(response)
    }
}
