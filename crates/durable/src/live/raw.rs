//! Values without the objects of a provider. These can have a header or a key.

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, ContentKind, Raw, ToolOutput,
};

pub(crate) fn update_without_raw(update: &AgentResponseUpdate) -> AgentResponseUpdate {
    let mut update = update.clone();
    update.raw = Raw::default();
    update.contents.iter_mut().for_each(clean);
    update
}

pub(crate) fn answer_without_raw(answer: &AgentResponse) -> AgentResponse {
    let mut answer = answer.clone();
    answer.raw = Raw::default();
    for message in &mut answer.messages {
        message.raw = Raw::default();
        message.contents.iter_mut().for_each(clean);
    }
    answer
}

/// Also the contents inside of this one.
fn clean(content: &mut Content) {
    content.raw = Raw::default();
    let list = match &mut content.kind {
        ContentKind::FunctionResult(result) => &mut result.items,
        ContentKind::CodeInterpreterCall(call) => &mut call.inputs,
        ContentKind::CodeInterpreterResult(result) => &mut result.outputs,
        ContentKind::SearchResult(result) => &mut result.items,
        ContentKind::ShellResult(result) => &mut result.outputs,
        ContentKind::ImageGenerationResult(result) => {
            return result.outputs.iter_mut().for_each(clean_output);
        }
        ContentKind::McpResult(result) => return result.output.iter_mut().for_each(clean_output),
        ContentKind::ComputerResult(result) => {
            return result.screenshot.iter_mut().for_each(|one| clean(one));
        }
        ContentKind::ApprovalRequest(request) => return clean(&mut request.function_call),
        ContentKind::ApprovalResponse(answer) => {
            return answer.function_call.iter_mut().for_each(|one| clean(one));
        }
        _ => return,
    };
    list.iter_mut().flatten().for_each(clean);
}

fn clean_output(output: &mut ToolOutput) {
    match output {
        ToolOutput::Content(content) => clean(content),
        ToolOutput::List(list) => list.iter_mut().for_each(clean_output),
        ToolOutput::Json(_) => {}
    }
}
