use axum::{
    extract::{Path, State},
    response::sse::{Event, Sse},
};
use futures::stream::Stream;
use std::convert::Infallible;
use tokio::sync::mpsc;

use crate::core::stream::StreamEvent;

pub async fn sse_handler(
    State(state): State<std::sync::Arc<crate::gateway::runner::AppState>>,
    Path(chat_id): Path<String>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let (tx, mut rx) = mpsc::channel::<StreamEvent>(32);

    {
        let mut subscribers = state.sse_subscribers.lock().await;
        subscribers
            .entry(chat_id.clone())
            .or_insert_with(Vec::new)
            .push(tx);
    }

    let stream = async_stream::stream! {
        while let Some(event) = rx.recv().await {
            let (event_type, data) = match event {
                StreamEvent::Thinking(text) => ("thinking", text),
                StreamEvent::ToolCall { name, arguments } => {
                    ("tool_call", format!("{}({})", name, arguments))
                }
                StreamEvent::ToolResult { name, result } => {
                    ("tool_result", format!("{}: {}", name, result))
                }
                StreamEvent::TextChunk(text) => ("text", text),
                StreamEvent::Done { answer } => ("done", answer),
                StreamEvent::Error(err) => ("error", err),
            };
            yield Ok(Event::default().event(event_type).data(data));
        }
    };

    Sse::new(stream).keep_alive(
        axum::response::sse::KeepAlive::new()
            .interval(std::time::Duration::from_secs(15))
            .text("ping"),
    )
}
