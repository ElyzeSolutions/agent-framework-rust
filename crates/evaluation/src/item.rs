//! What an evaluator scores.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::Tool;
use agent_framework_core::types::{Content, FunctionCall, Message, Role};

use crate::answer::is_function;
use crate::{ConversationSplit, ConversationSplitter, ExpectedToolCall};

/// One question with its answer. The conversation is the only source: question and answer come from it through the split.
///
/// A copy is cheap: it shares the conversation.
#[derive(Clone)]
pub struct EvalItem {
    messages: Arc<[Message]>,
    /// The items of one conversation share its messages, and each item ends at another place.
    end: usize,
    /// What the agent could call. Empty when nobody knows it.
    pub tools: Arc<[Tool]>,
    /// A document that the answer should follow.
    pub context: Option<Arc<str>>,
    /// The answer that somebody expects.
    pub expected_output: Option<Arc<str>>,
    /// The tool calls that somebody expects.
    pub expected_tool_calls: Vec<ExpectedToolCall>,
    /// Where the answer starts. `None` is [`ConversationSplit::LastTurn`].
    pub split: Option<Arc<dyn ConversationSplitter>>,
}

impl EvalItem {
    /// An item with this conversation.
    #[must_use]
    pub fn new(conversation: Vec<Message>) -> Self {
        let end = conversation.len();
        Self::part(conversation.into(), end)
    }

    fn part(messages: Arc<[Message]>, end: usize) -> Self {
        Self {
            messages,
            end,
            tools: Arc::default(),
            context: None,
            expected_output: None,
            expected_tool_calls: Vec::new(),
            split: None,
        }
    }

    /// Makes one item for each message of a person. An item has all messages from the start to the answer of its turn.
    ///
    /// Items can share their tools and their context: give a clone of one `Arc` to [`with_tools`](Self::with_tools) and
    /// [`with_context`](Self::with_context).
    #[must_use]
    pub fn per_turn(conversation: Vec<Message>) -> Vec<Self> {
        let people = conversation.iter().enumerate();
        let people = people.filter(|(_, message)| message.role == Role::USER);
        let ends = people.map(|(place, _)| place).skip(1);
        let mut ends: Vec<_> = ends.collect();
        if conversation
            .iter()
            .any(|message| message.role == Role::USER)
        {
            ends.push(conversation.len());
        }
        let messages: Arc<[Message]> = conversation.into();
        ends.into_iter()
            .map(|end| Self::part(Arc::clone(&messages), end))
            .collect()
    }

    /// Sets what the agent could call. Tools of the service are left out: they have no schema.
    #[must_use]
    pub fn with_tools(mut self, tools: impl Into<Arc<[Tool]>>) -> Self {
        self.tools = tools.into();
        if !self.tools.iter().all(is_function) {
            let functions = self.tools.iter().filter(|tool| is_function(tool));
            self.tools = functions.cloned().collect();
        }
        self
    }

    /// Sets the document that the answer should follow.
    #[must_use]
    pub fn with_context(mut self, context: impl Into<Arc<str>>) -> Self {
        self.context = Some(context.into());
        self
    }

    /// Sets the answer that somebody expects.
    #[must_use]
    pub fn with_expected_output(mut self, output: impl Into<Arc<str>>) -> Self {
        self.expected_output = Some(output.into());
        self
    }

    /// Sets the tool calls that somebody expects.
    #[must_use]
    pub fn with_expected_tool_calls(
        mut self,
        calls: impl IntoIterator<Item = ExpectedToolCall>,
    ) -> Self {
        self.expected_tool_calls = calls.into_iter().collect();
        self
    }

    /// Sets where the answer starts.
    #[must_use]
    pub fn with_split(mut self, split: impl ConversationSplitter + 'static) -> Self {
        self.split = Some(Arc::new(split));
        self
    }

    /// All messages.
    #[must_use]
    pub fn conversation(&self) -> &[Message] {
        self.messages.get(..self.end).unwrap_or(&self.messages)
    }

    /// The messages of the question and those of the answer.
    #[must_use]
    pub fn split_messages(&self) -> (&[Message], &[Message]) {
        match &self.split {
            Some(split) => self.split_with(split.as_ref()),
            None => self.split_with(&ConversationSplit::LastTurn),
        }
    }

    /// The same as [`split_messages`](Self::split_messages) with another split.
    #[must_use]
    pub fn split_with(&self, split: &dyn ConversationSplitter) -> (&[Message], &[Message]) {
        let messages = self.conversation();
        let length = split.question_length(messages).min(messages.len());
        messages.split_at_checked(length).unwrap_or((messages, &[]))
    }

    /// The texts of the person in the question, with one space between them.
    #[must_use]
    pub fn query(&self) -> String {
        join_texts(self.split_messages().0, &Role::USER)
    }

    /// The texts of the model in the answer, with one space between them.
    #[must_use]
    pub fn response(&self) -> String {
        join_texts(self.split_messages().1, &Role::ASSISTANT)
    }

    /// All function calls of the conversation. A call without a name is not one of them.
    pub fn tool_calls(&self) -> impl Iterator<Item = &FunctionCall> {
        let contents = self
            .conversation()
            .iter()
            .flat_map(|message| &message.contents);
        contents
            .filter_map(Content::as_function_call)
            .filter(|call| !call.name.is_empty())
    }

    /// True when a message has an image.
    #[must_use]
    pub fn has_image(&self) -> bool {
        let is_image = |content: &Content| {
            content.as_media().is_some()
                && content
                    .has_top_level_media_type("image")
                    .unwrap_or_default()
        };
        self.conversation()
            .iter()
            .any(|message| message.contents.iter().any(is_image))
    }
}

fn join_texts(messages: &[Message], role: &Role) -> String {
    let texts = messages.iter().filter(|message| message.role == *role);
    let texts = texts.map(Message::text).filter(|text| !text.is_empty());
    let joined = texts.collect::<Vec<_>>().join(" ");
    joined.trim().to_owned()
}

/// Shows sizes and no texts, because the conversation belongs to a person.
impl fmt::Debug for EvalItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EvalItem")
            .field("messages", &self.end)
            .field("tools", &self.tools)
            .finish_non_exhaustive()
    }
}
