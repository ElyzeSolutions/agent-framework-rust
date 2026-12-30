//! Copies that hold nothing of the provider.

use super::{Content, ContentKind, ToolOutput};

impl Content {
    /// A copy without the values of the provider, also in the parts inside. `clone` keeps them.
    #[must_use]
    pub fn detached(&self) -> Self {
        let mut copy = self.clone();
        copy.drop_raw();
        copy
    }

    fn drop_raw(&mut self) {
        if !self.raw.is_empty() {
            tracing::debug!(
                content = self.type_name(),
                "the copy does not hold the value of the provider"
            );
            self.raw.clear();
        }
        self.for_each_inner(&mut Self::drop_raw);
    }

    /// Calls a function for each content that is directly inside of this one.
    fn for_each_inner(&mut self, act: &mut dyn FnMut(&mut Self)) {
        let list = match &mut self.kind {
            ContentKind::FunctionResult(body) => &mut body.items,
            ContentKind::SearchResult(body) => &mut body.items,
            ContentKind::CodeInterpreterCall(body) => &mut body.inputs,
            ContentKind::CodeInterpreterResult(body) => &mut body.outputs,
            ContentKind::ShellResult(body) => &mut body.outputs,
            ContentKind::ImageGenerationResult(body) => {
                return body
                    .outputs
                    .iter_mut()
                    .for_each(|output| in_output(output, act));
            }
            ContentKind::McpResult(body) => {
                return body
                    .output
                    .iter_mut()
                    .for_each(|output| in_output(output, act));
            }
            ContentKind::ApprovalRequest(body) => return act(&mut body.function_call),
            ContentKind::ApprovalResponse(body) => {
                return body.function_call.as_deref_mut().into_iter().for_each(act);
            }
            ContentKind::ComputerResult(body) => {
                return body.screenshot.as_deref_mut().into_iter().for_each(act);
            }
            _ => return,
        };
        list.iter_mut().flatten().for_each(act);
    }
}

fn in_output(output: &mut ToolOutput, act: &mut dyn FnMut(&mut Content)) {
    match output {
        ToolOutput::Content(content) => act(content),
        ToolOutput::List(items) => items.iter_mut().for_each(|item| in_output(item, act)),
        ToolOutput::Json(_) => {}
    }
}
