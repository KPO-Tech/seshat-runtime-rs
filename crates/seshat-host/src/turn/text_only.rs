//! A model the catalogue says reads no image, given a line in each picture's place: its provider refuses such a request
//! whole, and a picture kept in a conversation would have it refused at every turn after.

use std::sync::Arc;

use seshat_core_types::{ContentBlock, ToolResultContent};
use seshat_model_api::{CancellationToken, EventStream, Model, ModelRequest};

const LEFT_OUT: &str = "[A picture was here: this model reads text only, so it was not sent.]";

/// A model that is sent no picture.
pub(crate) struct TextOnly(pub(crate) Arc<dyn Model>);

impl Model for TextOnly {
    fn stream(&self, request: &ModelRequest, cancel: CancellationToken) -> EventStream {
        match without_pictures(request) {
            Some(without) => self.0.stream(&without, cancel),
            None => self.0.stream(request, cancel),
        }
    }
}

/// The request with a line in each picture's place; `None` when it holds none, and goes as it is.
fn without_pictures(request: &ModelRequest) -> Option<ModelRequest> {
    let pictured = |block: &ContentBlock| match block {
        ContentBlock::Image { .. } => true,
        ContentBlock::ToolResult { content, .. } => content
            .iter()
            .any(|part| matches!(part, ToolResultContent::Image { .. })),
        _ => false,
    };
    if !request
        .messages
        .iter()
        .any(|message| message.content.iter().any(pictured))
    {
        return None;
    }
    // A whole copy, so that whatever a request comes to hold goes with it; made only for a call that holds a picture.
    let mut request = request.clone();
    for block in request.messages.iter_mut().flat_map(|message| &mut message.content) {
        match block {
            ContentBlock::Image { .. } => *block = ContentBlock::text(LEFT_OUT),
            ContentBlock::ToolResult { content, .. } => {
                for part in content {
                    if matches!(part, ToolResultContent::Image { .. }) {
                        *part = ToolResultContent::Text { text: LEFT_OUT.into() };
                    }
                }
            }
            _ => {}
        }
    }
    Some(request)
}
