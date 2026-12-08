//! Host-independent event and user-message models.

/// Event types that can mutate the durable session anchor projection.
pub const FOLDABLE_EVENT_TYPES: &[&str] = &[
    "user/message",
    "tool/call",
    "tool/ptc-dispatch-start",
    "tool/ptc-dispatch",
    "turn/end",
];

/// Event types observed by the live session runtime (includes `plan/mode`).
pub const LIVE_EVENT_TYPES: &[&str] = &[
    "user/message",
    "tool/call",
    "tool/ptc-dispatch-start",
    "tool/ptc-dispatch",
    "turn/end",
    "plan/mode",
];

/// Extracted user-message fields needed for first-turn intent classification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageView {
    pub source_kind: Option<String>,
    pub text: String,
}

/// Normalized DeepSeek Harness session event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEventKind {
    UserMessage(MessageView),
    ToolCall,
    PtcDispatchStart,
    PtcDispatch,
    TurnEnd,
    PlanMode,
    Other,
}

impl SessionEventKind {
    /// Construct a normalized event from a wire event type string and optional extracted message.
    pub fn from_parts(event_type: &str, message: Option<MessageView>) -> Self {
        match event_type {
            "user/message" => match message {
                Some(view) => Self::UserMessage(view),
                None => Self::UserMessage(MessageView {
                    source_kind: None,
                    text: String::new(),
                }),
            },
            "tool/call" => Self::ToolCall,
            "tool/ptc-dispatch-start" => Self::PtcDispatchStart,
            "tool/ptc-dispatch" => Self::PtcDispatch,
            "turn/end" => Self::TurnEnd,
            "plan/mode" => Self::PlanMode,
            _ => Self::Other,
        }
    }
}
