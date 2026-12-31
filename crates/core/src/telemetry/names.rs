//! The names of the attributes, as in the conventions of `OpenTelemetry` for generative AI.

/// What a span or a measurement is about: one of the names in [`operation`].
pub const OPERATION: &str = "gen_ai.operation.name";
/// The short name of an error.
pub const ERROR_TYPE: &str = "error.type";
/// The address of the service.
pub const SERVER_ADDRESS: &str = "server.address";
/// The port of the service.
pub const SERVER_PORT: &str = "server.port";
/// An address without user, password, path and query.
pub const URL_FULL: &str = "url.full";

/// The provider, in the latest conventions.
pub const PROVIDER_NAME: &str = "gen_ai.provider.name";
/// The provider, in the baseline.
pub const SYSTEM: &str = "gen_ai.system";

/// The model that the request asks for.
pub const REQUEST_MODEL: &str = "gen_ai.request.model";
/// How many answers the request asks for.
pub const CHOICE_COUNT: &str = "gen_ai.request.choice.count";
/// The seed of the request.
pub const SEED: &str = "gen_ai.request.seed";
/// The temperature of the request.
pub const TEMPERATURE: &str = "gen_ai.request.temperature";
/// The `top_p` of the request.
pub const TOP_P: &str = "gen_ai.request.top_p";
/// The `top_k` of the request.
pub const TOP_K: &str = "gen_ai.request.top_k";
/// `true` for a request whose answer comes in parts.
pub const STREAM: &str = "gen_ai.request.stream";
/// Which API of `OpenAI` got the request: `responses` or `chat_completions`. The client of the service writes it.
pub const OPENAI_API_TYPE: &str = "openai.api.type";
/// The most tokens of the answer.
pub const MAX_TOKENS: &str = "gen_ai.request.max_tokens";
/// The texts that end the answer, as a JSON list.
pub const STOP_SEQUENCES: &str = "gen_ai.request.stop_sequences";
/// The frequency penalty of the request.
pub const FREQUENCY_PENALTY: &str = "gen_ai.request.frequency_penalty";
/// The presence penalty of the request.
pub const PRESENCE_PENALTY: &str = "gen_ai.request.presence_penalty";
/// The forms of an embedding, as a JSON list.
pub const ENCODING_FORMATS: &str = "gen_ai.request.encoding_formats";
/// The numbers in each embedding.
pub const DIMENSION_COUNT: &str = "gen_ai.embeddings.dimension.count";
/// More options of a request, as JSON. It is private data.
pub const REQUEST_PROPERTIES: &str = "agent_framework.request.additional_properties";
/// More values of an answer, as JSON. It is private data.
pub const RESPONSE_PROPERTIES: &str = "agent_framework.response.additional_properties";

/// The id of the answer.
pub const RESPONSE_ID: &str = "gen_ai.response.id";
/// The model that answered.
pub const RESPONSE_MODEL: &str = "gen_ai.response.model";
/// Why the answer ended, as a JSON list.
pub const FINISH_REASONS: &str = "gen_ai.response.finish_reasons";
/// The seconds until the first part of a stream came.
pub const TIME_TO_FIRST_CHUNK: &str = "gen_ai.response.time_to_first_chunk";

/// The tokens of the request.
pub const INPUT_TOKENS: &str = "gen_ai.usage.input_tokens";
/// The tokens of the answer.
pub const OUTPUT_TOKENS: &str = "gen_ai.usage.output_tokens";
/// The tokens that the service put into its cache.
pub const CACHE_CREATION_TOKENS: &str = "gen_ai.usage.cache_creation.input_tokens";
/// The tokens that the service read from its cache.
pub const CACHE_READ_TOKENS: &str = "gen_ai.usage.cache_read.input_tokens";
/// The tokens of the reasoning.
pub const REASONING_TOKENS: &str = "gen_ai.usage.reasoning.output_tokens";
/// The kind of the tokens in a measurement: `input` or `output`.
pub const TOKEN_TYPE: &str = "gen_ai.token.type";

/// The id of an agent.
pub const AGENT_ID: &str = "gen_ai.agent.id";
/// The name of an agent.
pub const AGENT_NAME: &str = "gen_ai.agent.name";
/// The description of an agent.
pub const AGENT_DESCRIPTION: &str = "gen_ai.agent.description";
/// The id of a conversation.
pub const CONVERSATION_ID: &str = "gen_ai.conversation.id";
/// The tools of an agent, as JSON.
pub const TOOL_DEFINITIONS: &str = "gen_ai.tool.definitions";

/// The messages of the request, as JSON.
pub const INPUT_MESSAGES: &str = "gen_ai.input.messages";
/// The messages of the answer, as JSON.
pub const OUTPUT_MESSAGES: &str = "gen_ai.output.messages";
/// The instructions, as JSON.
pub const SYSTEM_INSTRUCTIONS: &str = "gen_ai.system_instructions";

/// The name of a tool.
pub const TOOL_NAME: &str = "gen_ai.tool.name";
/// The kind of a tool. It is always `function`.
pub const TOOL_TYPE: &str = "gen_ai.tool.type";
/// The description of a tool.
pub const TOOL_DESCRIPTION: &str = "gen_ai.tool.description";
/// The id of a call.
pub const TOOL_CALL_ID: &str = "gen_ai.tool.call.id";
/// The arguments of a call, as JSON.
pub const TOOL_ARGUMENTS: &str = "gen_ai.tool.call.arguments";
/// The result of a call.
pub const TOOL_RESULT: &str = "gen_ai.tool.call.result";
/// The name of a tool in a measurement.
pub const FUNCTION_NAME: &str = "agent_framework.function.name";
/// The seconds that a tool ran.
pub const FUNCTION_DURATION: &str = "agent_framework.function.invocation.duration";
/// The name of the server that a tool belongs to.
pub const TOOL_SERVER_NAME: &str = "microsoft.tool.server.name";

/// The id of a workflow.
pub const WORKFLOW_ID: &str = "workflow.id";
/// The name that the program gave to a workflow.
pub const WORKFLOW_NAME: &str = "gen_ai.workflow.name";
/// What a workflow is for.
pub const WORKFLOW_DESCRIPTION: &str = "workflow.description";
/// The graph of a workflow, as JSON.
pub const WORKFLOW_DEFINITION: &str = "workflow.definition";
/// The name of a workflow on the span of its build.
pub const WORKFLOW_BUILDER_NAME: &str = "workflow_builder.name";
/// The description of a workflow on the span of its build.
pub const WORKFLOW_BUILDER_DESCRIPTION: &str = "workflow_builder.description";
/// The id of an executor.
pub const EXECUTOR_ID: &str = "executor.id";
/// The kind of an executor.
pub const EXECUTOR_TYPE: &str = "executor.type";
/// On the span of an executor `standard` or `response`, on the span of a sent message the type of its data.
pub const MESSAGE_TYPE: &str = "message.type";
/// The type of the data that an executor gets.
pub const MESSAGE_PAYLOAD_TYPE: &str = "message.payload_type";
/// The only executor that gets a sent message.
pub const MESSAGE_DESTINATION: &str = "message.destination_executor_id";
/// The executor that sent the message at an edge.
pub const MESSAGE_SOURCE_ID: &str = "message.source_id";
/// The only executor that gets the message at an edge.
pub const MESSAGE_TARGET_ID: &str = "message.target_id";
/// The kind of a group of edges.
pub const EDGE_GROUP_TYPE: &str = "edge_group.type";
/// The id of a group of edges.
pub const EDGE_GROUP_ID: &str = "edge_group.id";
/// Whether a group of edges took the message.
pub const EDGE_GROUP_DELIVERED: &str = "edge_group.delivered";
/// What a group of edges did with the message.
pub const EDGE_GROUP_DELIVERY_STATUS: &str = "edge_group.delivery_status";

/// The values of [`OPERATION`].
pub mod operation {
    /// One request to a model.
    pub const CHAT: &str = "chat";
    /// One request for embeddings.
    pub const EMBEDDINGS: &str = "embeddings";
    /// One run of an agent.
    pub const INVOKE_AGENT: &str = "invoke_agent";
    /// One run of a tool.
    pub const EXECUTE_TOOL: &str = "execute_tool";
    /// One run of a workflow.
    pub const INVOKE_WORKFLOW: &str = "invoke_workflow";
}
