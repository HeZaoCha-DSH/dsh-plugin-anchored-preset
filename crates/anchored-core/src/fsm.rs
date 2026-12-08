//! Pure, monotonic, deadlock-free session anchor FSM.
//!
//! State transitions fold durable DeepSeek Harness session events:
//! - First real `user/message` (`source_kind == "user"` with non-whitespace text)
//!   locks `mode` once for the session. Synthetic reminders (`plan-mode`,
//!   `time-context`, `tool-registry`) never classify.
//! - Any `tool/call` or `tool/ptc-dispatch-start` promotes `promoted = true`.
//! - Any `turn/end` after a classified user message (or after `turn/start` in an
//!   anchored session) promotes `promoted = true` when `promote_on_turn_end` is
//!   enabled, eliminating the Turn-2+ deadlock when Turn 1 answered pure prose.

use serde::{Deserialize, Serialize};

use crate::classifier::{AnchorMode, classify_task};
use crate::config::CoreConfig;

/// Durable projection state stored per session (`agentOfficeAnchoredBootstrap`).
///
/// Field names (`mode`, `promoted`) are backward-compatible with v1 persisted
/// states (`{ mode: "weak" | "spec" | "react" | null, promoted: boolean }`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionAnchorState {
    pub mode: Option<AnchorMode>,
    #[serde(default)]
    pub promoted: bool,
}

/// Normalized session event envelope passed from the TypeScript projection / listener.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventInput {
    /// Durable event type (`"user/message"`, `"tool/call"`, `"turn/end"`, etc.).
    pub event_type: String,
    /// `message.source.kind` for `"user/message"` events (`"user"`, `"plan-mode"`, etc.).
    #[serde(default)]
    pub source_kind: Option<String>,
    /// Extracted plain text for `"user/message"` events.
    #[serde(default)]
    pub text: Option<String>,
}

/// Fold one durable session event into [`SessionAnchorState`].
///
/// Invariants:
/// - `promoted` is monotonic (`true` never reverts to `false`).
/// - `mode` is write-once (`Some(m)` never changes across later turns).
/// - Synthetic user-role reminders (`source_kind != Some("user")`) never set `mode`.
pub fn fold_event(
    state: SessionAnchorState,
    event: &SessionEventInput,
    config: &CoreConfig,
) -> SessionAnchorState {
    match event.event_type.as_str() {
        "user/message" => {
            if state.mode.is_some() {
                return state;
            }
            if event.source_kind.as_deref() != Some("user") {
                return state;
            }
            let Some(raw_text) = event.text.as_deref() else {
                return state;
            };
            let trimmed = raw_text.trim();
            if trimmed.is_empty() {
                return state;
            }
            let mode = classify_task(trimmed, config.max_classify_bytes);
            SessionAnchorState {
                mode: Some(mode),
                promoted: state.promoted,
            }
        }
        "tool/call" | "tool/ptc-dispatch-start" | "tool/ptc-dispatch" => {
            if state.promoted {
                state
            } else {
                SessionAnchorState {
                    mode: state.mode,
                    promoted: true,
                }
            }
        }
        "turn/end" => {
            if !config.promote_on_turn_end || state.promoted || state.mode.is_none() {
                state
            } else {
                SessionAnchorState {
                    mode: state.mode,
                    promoted: true,
                }
            }
        }
        _ => state,
    }
}

#[cfg(test)]
mod tests {
    use super::{SessionAnchorState, SessionEventInput, fold_event};
    use crate::classifier::AnchorMode;
    use crate::config::CoreConfig;

    #[test]
    fn pure_qa_first_turn_promotes_on_turn_end_without_deadlock() {
        let cfg = CoreConfig::default();
        let s0 = SessionAnchorState::default();
        let s1 = fold_event(
            s0,
            &SessionEventInput {
                event_type: "user/message".to_owned(),
                source_kind: Some("user".to_owned()),
                text: Some("你好！".to_owned()),
            },
            &cfg,
        );
        assert_eq!(s1.mode, Some(AnchorMode::GeneralWeak));
        assert!(!s1.promoted);

        // Model replies in prose without calling any tool; turn ends.
        let s2 = fold_event(
            s1,
            &SessionEventInput {
                event_type: "turn/end".to_owned(),
                source_kind: None,
                text: None,
            },
            &cfg,
        );
        assert_eq!(s2.mode, Some(AnchorMode::GeneralWeak));
        assert!(s2.promoted);
    }

    #[test]
    fn synthetic_system_reminders_never_classify_mode() {
        let cfg = CoreConfig::default();
        let s0 = SessionAnchorState::default();
        let s1 = fold_event(
            s0,
            &SessionEventInput {
                event_type: "user/message".to_owned(),
                source_kind: Some("plan-mode".to_owned()),
                text: Some("The user switched this session to plan mode.".to_owned()),
            },
            &cfg,
        );
        assert_eq!(s1.mode, None);
        assert!(!s1.promoted);
    }

    #[test]
    fn deserializes_legacy_v1_projection_snapshots() {
        let parsed: SessionAnchorState =
            serde_json::from_str(r#"{"mode":"spec","promoted":false}"#).unwrap();
        assert_eq!(parsed.mode, Some(AnchorMode::SpecFix));
        assert!(!parsed.promoted);

        let null_mode: SessionAnchorState =
            serde_json::from_str(r#"{"mode":null,"promoted":true}"#).unwrap();
        assert_eq!(null_mode.mode, None);
        assert!(null_mode.promoted);
    }

    #[test]
    fn promotion_is_monotonic_and_mode_is_write_once() {
        let mut rng = fastrand::Rng::with_seed(0x5E55_2026);
        let event_types = [
            "user/message",
            "tool/call",
            "tool/ptc-dispatch-start",
            "turn/end",
            "step/end",
        ];
        let sources = [Some("user"), Some("time-context"), None];
        let texts = [Some("修复报错"), Some("开发新游戏"), Some("   "), None];
        let cfg = CoreConfig::default();

        for _ in 0..1000 {
            let mut state = SessionAnchorState::default();
            let seq_len = rng.usize(0..32);
            for _ in 0..seq_len {
                let prev = state;
                let input = SessionEventInput {
                    event_type: event_types[rng.usize(0..event_types.len())].to_owned(),
                    source_kind: sources[rng.usize(0..sources.len())].map(str::to_owned),
                    text: texts[rng.usize(0..texts.len())].map(str::to_owned),
                };
                state = fold_event(state, &input, &cfg);
                if prev.promoted {
                    assert!(state.promoted);
                }
                if prev.mode.is_some() {
                    assert_eq!(state.mode, prev.mode);
                }
            }
        }
    }
}
