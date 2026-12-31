//! The JSON of `ChatKit`: threads, their items, and the events for the browser.
//!
//! These are the types of the package `openai-chatkit` 1.6.6 for Python that a program needs to keep threads and to answer in them.
//! The requests of the browser are not here. A field that is not set is not written, as the server of that package does.

mod assistant;
mod event;
mod item;
mod open;
mod question;
mod task;
mod thread;
mod user;

pub use assistant::{
    Annotation, AssistantMessageContent, AssistantMessageItem, EntitySource, FileSource, Source,
    UrlSource,
};
pub use event::{
    AssistantMessageTextDelta, ErrorEvent, ThreadCreatedEvent, ThreadItemAddedEvent,
    ThreadItemDoneEvent, ThreadItemRemovedEvent, ThreadItemReplacedEvent, ThreadItemUpdate,
    ThreadItemUpdatedEvent, ThreadStreamEvent, ThreadUpdatedEvent,
};
pub use item::{
    ClientToolCallItem, ClientToolCallStatus, EndOfTurnItem, GeneratedImage, GeneratedImageItem,
    HiddenContextItem, ItemKind, SdkHiddenContextItem, ThreadItem, WidgetItem,
};
pub use question::{
    ChoiceOption, FreeformInput, MultipleChoiceInput, StructuredInput, StructuredInputAnswer,
    StructuredInputItem, StructuredInputStatus,
};
pub use task::{
    CustomTask, FileTask, ImageTask, SearchTask, Task, TaskItem, ThoughtTask, Workflow,
    WorkflowItem, WorkflowSummary,
};
pub use thread::{ClosedStatus, LockedStatus, Page, Thread, ThreadStatus};
pub use user::{
    Attachment, FileAttachment, ImageAttachment, InferenceOptions, ToolChoice, UploadDescriptor,
    UserMessageContent, UserMessageItem, UserMessageTag, UserMessageText,
};
