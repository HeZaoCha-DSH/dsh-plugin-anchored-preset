//! Tolerant N-API object readers for DSH session events and user messages.
//!
//! Reads only the fields needed for classification and state folding, capping
//! accumulated text at `max_bytes` so large image/base64 payloads are never
//! copied or serialized across FFI. Malformed or unexpected field types are
//! treated as absent rather than throwing.

use anchored_core::classifier::truncate_utf8_prefix;
use anchored_core::event::{MessageView, SessionEventKind};
use napi::bindgen_prelude::{Array, Object};

fn push_bounded_part(buf: &mut String, part: &str, max_bytes: usize) {
    if part.is_empty() || buf.len() >= max_bytes {
        return;
    }
    if !buf.is_empty() {
        buf.push(' ');
    }
    let remaining = max_bytes.saturating_sub(buf.len());
    if remaining == 0 {
        return;
    }
    buf.push_str(truncate_utf8_prefix(part, remaining));
}

fn read_source_kind(obj: &Object<'_>) -> Option<String> {
    let source = obj.get::<Object<'_>>("source").ok().flatten()?;
    source.get::<String>("kind").ok().flatten()
}

const MAX_CONTENT_BLOCKS: u32 = 256;

/// Tolerantly extract `{ sourceKind, text }` from a `UserMessage` or claimed inbox payload.
pub fn extract_message_view(raw: &Object<'_>, max_bytes: usize) -> MessageView {
    let nested = raw.get::<Object<'_>>("message").ok().flatten();
    let target = nested.as_ref().unwrap_or(raw);

    let source_kind = read_source_kind(target).or_else(|| read_source_kind(raw));

    let mut text = String::new();
    if let Some(content) = target.get::<Array<'_>>("content").ok().flatten() {
        let block_limit = content.len().min(MAX_CONTENT_BLOCKS);
        for idx in 0..block_limit {
            if text.len() >= max_bytes {
                break;
            }
            if let Ok(Some(s)) = content.get::<String>(idx) {
                push_bounded_part(&mut text, &s, max_bytes);
            } else if let Ok(Some(block)) = content.get::<Object<'_>>(idx)
                && let Ok(Some(block_text)) = block.get::<String>("text")
            {
                push_bounded_part(&mut text, &block_text, max_bytes);
            }
        }
    }

    MessageView { source_kind, text }
}

/// Tolerantly extract a [`SessionEventKind`] from a host `SessionEvent` object.
pub fn extract_session_event(event: &Object<'_>, max_bytes: usize) -> SessionEventKind {
    let event_type = event
        .get::<String>("type")
        .ok()
        .flatten()
        .unwrap_or_default();
    if event_type == "user/message" {
        let msg = event
            .get::<Object<'_>>("data")
            .ok()
            .flatten()
            .map(|data| extract_message_view(&data, max_bytes));
        SessionEventKind::from_parts(&event_type, msg)
    } else {
        SessionEventKind::from_parts(&event_type, None)
    }
}
