# Surprises in the Python framework

The expected results show what Microsoft Agent Framework for Python 1.29.0 (`agent-framework-openai` 1.19.1) does. Some of these
results do not look right. They stay in `expected/` as they are, and this page says why they are strange. A port can copy the
behavior or do better. When it does better, the reason belongs in `docs/differences.md`.

## Looks like a bug

### A call without a `call_id` is lost in a stream

Scenarios: `call_ids/empty` and `call_ids/empty_in_a_stream`.

Without a stream the framework puts its own id in the place of the empty one, and the tool runs. In a stream the call goes away
without a word: no update, no message in the history and no tool. The run ends with the finish reason `tool_calls`, so a caller
waits for a call that it cannot see.

### Two calls with the same `call_id` become one in a stream

Scenario: `call_ids/same_in_one_batch`.

Without a stream both calls run and get their own result. In a stream the second call replaces the first one. The tool runs once,
and the model gets one result. The framework gives each call its own `af-call-` id for this case, but the stream joins the updates
by `call_id`.

### The arguments of a remote tool are lost in a stream

Scenario: `basics/hosted_tools`.

A tool of a remote server (`mcp_call`) gets its arguments in the events `response.mcp_call_arguments.*`. The client ignores these
events and keeps the empty text from the event that opens the item. The caller sees a call without arguments, and with
`store` = false the next request tells the model that the arguments were empty. Without a stream they are right.

### The search words are not in the call of a stream

Scenarios: `basics/hosted_tools` and `recorded/web_search`.

The service opens a web search with `{"type": "search"}` and sends the search words when the item is done. The client reads the
arguments of the call only from the event that opens the item. So the call has no search words in a stream. They are in the
result, and the next request has them. Without a stream the call has them too. For a file search the model server of this package
assumes the same.

### A call without a result stays in the history

Scenario: `stop/before_a_tool`.

The caller stops after it has read a call and before the tool starts. The history keeps the call. The next request has the call
without a result, and the real service refuses such a request. The same happens in each later turn of the session. When the caller
stops a moment later, while the tool runs, the history keeps nothing.

### A failed answer is a good answer

Scenario: `errors/failed_answer`.

The provider ends an answer with the status `failed` and an error. The framework reports no error. The caller gets the half text
with an empty finish reason, and the history keeps it. When the failed answer has a call in it, the tool runs. A test of
Microsoft wants the empty finish reason, but no test says that the error can go away.

### The check of the arguments depends on an earlier request

Scenario: `basics/unknown_argument`.

The client puts `additionalProperties: false` into the schema of a tool before it sends the request. It writes into the schema
that the tool itself keeps. From then on the tool refuses an argument that its schema does not name. The same tool accepts this
argument when no request was sent before, for example when a host calls the tool directly.

### The answer misses calls that ran with a standing approval

Scenarios: `approvals/standing_for_a_tool`, `approvals/standing_for_arguments` and `approvals/standing_rule`.

The middleware approves a call and starts the agent again. Without a stream the caller gets the answer of the last start only. It
has the result of the tool, but not the call. The live updates show both. In both modes the token counts have the last start only,
so a program that adds up the costs counts too little.

### The half text is lost with standing approvals

Scenario: `stop/live_through_standing_approvals`.

The caller stops in the middle of the text. The history keeps the half text, but not with the middleware for standing approvals.
There it ends with the result of the tool.

### A summary comes back to life

Scenarios: `compaction/second_summary` and `compaction/second_summary_in_a_stream`.

A summary that also covers the message of the user does not belong to the loop, because the loop does not own this message. The
loop without a stream then takes the marks away from the calls that the summary replaced. The next summary gets the first summary
and also the calls that are already in it. The same run with a stream needs one model request less.

### The caller gets texts that compaction wrote

Scenarios: `compaction/tool_result` and `compaction/context_window`.

These strategies replace old calls with a short text for the model. Without a stream the answer of the run has these texts as
messages of the assistant, next to the real calls. With a stream it does not have them.

### The summary request does not say `store` = false

Scenarios: `compaction/summarization` and `compaction/second_summary`.

The agent asks the provider to store nothing. The request for the summary has no `store` field, and the default of the service is
to store. So the whole conversation is stored after all. The strategy sends its request without options, and nothing warns about
it.

### A steering message is not in the history

Scenarios: `steering/while_a_tool_runs` and `steering/while_a_tool_runs_each_call_saved`.

The person writes a message while a tool runs, and the model gets it. When the history is saved at the end of a run, the message
is not in it. The next turn shows an answer to a question that nobody asked. When the history is saved after each model call, the
message is there.

### An agent that middleware ends has no answer

Scenario: `middleware/agent_terminates`.

`run` promises an `AgentResponse`. When agent middleware ends the run without an answer, the caller gets `None`. With a stream,
`get_final_response` gives an empty list. The results show it as a turn without `response`.

### The finish reason after the limit depends on the mode

Scenario: `limits/iterations_and_no_text`.

The last answer has a call and no text, so the framework writes its own text. Without a stream the finish reason stays
`tool_calls`, although the answer has no open call. With a stream it is `stop`.

### The order of results changes after the turn

Scenarios: `approvals/mixed_batch` and `approvals/mixed_batch_in_two_steps`.

The request that continues the run has the results in the order of the calls. The history has the results of the host first. So the
next turn sends the same conversation in another order, and the prompt cache of the provider does not find it.

## Good to know

These results are strange at first, but there is a reason or a document for them.

- **Text goes behind the calls.** The model writes a text and then calls a tool. The next request has the call first and then the
  text (`basics/several_rounds`, `approvals/text_and_two_calls_over_a_restart`). The client collects the text of a message and adds
  it at the end.
- **Code and image items do not go back.** With `store` = false the next request has the search items and the calls of a remote
  tool server, but not the items of the code interpreter and of image generation (`basics/hosted_tools`).
- **No session does not mean no service.** An agent without a session and without `store` uses `previous_response_id` inside one
  run, because the service stores by default (`history/no_session`, `basics/conversation_as_input`).
- **A tool that the model does not see.** `additional_tools` do not run. The framework gives their calls to the host
  (`basics/hidden_tool`). A test of Microsoft wants this.
- **The schema of a tool is sorted.** The framework sorts the keys of `parameters` at each level, so that the prompt cache finds
  them. The client then puts `additionalProperties` at the end. The schema of `response_format`, the arguments and the results keep
  their order (`basics/key_order`).
- **The last request still has the tools.** At the limit of the loop the request has `tool_choice` = none and still lists the tools
  (`limits/iterations`).
- **A budget ends with the run.** A pause for an approval ends a run. The next one has a new time limit and counts from the start
  again (`approvals/approve_with_a_new_time_budget`, `approvals/approve_after_the_iteration_limit`). The middleware for standing
  approvals keeps the budget in the session, and there the tool of a late decision does not run
  (`approvals/approve_after_the_time_limit`).
- **An approval that comes too late is used up.** When the turn may not run tools, the call gets an error result, and the same
  approval again runs nothing (`approvals/approve_without_tools`). The text speaks of a limit, also when the caller set
  `tool_choice` = none.
- **The first decision counts.** Two decisions for one request in one turn are not an error
  (`approvals/two_decisions_for_one_request`).
- **An unknown tool.** Its error result has no `af-call-` id, although the call has one (`basics/unknown_tool`).
- **Changed arguments.** The model never sees arguments that middleware changed. It sees its own arguments and the result of the
  others (`middleware/repair_arguments`, `middleware/repair_an_approved_call`). The new approval request has the arguments as an
  object, and all other requests have them as a JSON text.
- **One failed round is enough.** `max_consecutive_errors_per_request` = 2 stops the tools after the second failed round and not
  after the third one (`basics/too_many_errors`).
- **Compaction after a run is one run late.** With the history provider before the compaction provider, the compaction runs
  before the new messages are stored (`compaction/stored_history_after_a_run`).
- **An answer from agent middleware is not in the history.** The context providers do not run in this case
  (`middleware/agent_answers`).
- **Agent middleware can change the history.** The history is saved before the middleware gets the answer. In memory both hold the
  same objects, so a change in place is also in the next request (`middleware/agent_changes_the_answer`).
- **A caller that goes away.** When it stops in the text, the history keeps the half text (`stop/while_the_model_writes`). When it
  stops after a tool, the history keeps the call and the result, and the same input again is a second message
  (`stop/after_a_tool`). When it stops while a tool runs, the history keeps nothing, not even the input
  (`stop/while_a_tool_runs`). After an error the same input is not doubled (`errors/after_tools`).
- **One more request after an error.** When the service keeps the conversation, the framework gives it the results of the tools
  with `tool_choice` = none before the caller gets the error (`errors/after_tools_with_service`,
  `middleware/fail_the_run_with_service`). This follows the specification of the loop. It costs one more request that a caller does
  not see in the token counts.
- **Small differences between the modes.** Without a stream a call that goes back has `"status": "completed"`, and with a stream it
  has no status. Token counts in live updates are totals, not steps. The encrypted reasoning is on the first part without a stream
  and on the last part with one. With standing approvals and a stream the messages have no `author_name`.
- **Times in the session.** With standing approvals the session keeps `start_time` of a monotonic clock over a restart
  (`approvals/standing_questions_one_by_one`). This number has no meaning in another process.
- **An extra field and an extra update.** Each answer has `agent_framework.evaluation` with the tool definitions in its additional
  properties. A stream ends with one more update that only has this field.
