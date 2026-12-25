//! Pure, monotonic, deadlock-free session anchor FSM.
//!
//! Returns `None` when an event leaves [`SessionAnchorState`] unchanged so the
//! host projection `apply` can return the original state reference (`Object.is`).

use serde::{Deserialize, Serialize};

use crate::classifier::{AnchorMode, classify_task, detect_full_power_intent};
use crate::config::CoreConfig;
use crate::event::SessionEventKind;

fn is_false(value: &bool) -> bool {
    !*value
}

/// Durable projection state stored per session (`agentOfficeAnchoredBootstrap`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionAnchorState {
    pub mode: Option<AnchorMode>,
    #[serde(default)]
    pub promoted: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub full_power: bool,
}

/// Fold one normalized session event into [`SessionAnchorState`].
///
/// Returns `None` if the event produces no state transition, or `Some(next)`
/// when `mode`, `promoted`, or `full_power` changed.
pub fn fold_event(
    state: SessionAnchorState,
    event: &SessionEventKind,
    config: &CoreConfig,
) -> Option<SessionAnchorState> {
    match event {
        SessionEventKind::UserMessage(msg) => {
            if msg.source_kind.as_deref() != Some("user") {
                return None;
            }
            let trimmed = msg.text.trim();
            if trimmed.is_empty() {
                return None;
            }
            let intent = if config.full_power_auto_detect {
                detect_full_power_intent(trimmed)
            } else {
                None
            };
            if state.mode.is_none() {
                let mode = classify_task(trimmed, config.max_classify_bytes);
                return Some(SessionAnchorState {
                    mode: Some(mode),
                    promoted: state.promoted,
                    full_power: intent.unwrap_or(state.full_power),
                });
            }
            if let Some(next_fp) = intent
                && next_fp != state.full_power
            {
                return Some(SessionAnchorState {
                    mode: state.mode,
                    promoted: state.promoted,
                    full_power: next_fp,
                });
            }
            None
        }
        SessionEventKind::ToolCall
        | SessionEventKind::PtcDispatchStart
        | SessionEventKind::PtcDispatch => {
            if state.promoted {
                None
            } else {
                Some(SessionAnchorState {
                    mode: state.mode,
                    promoted: true,
                    full_power: state.full_power,
                })
            }
        }
        SessionEventKind::TurnEnd => {
            if !config.promote_on_turn_end || state.promoted || state.mode.is_none() {
                None
            } else {
                Some(SessionAnchorState {
                    mode: state.mode,
                    promoted: true,
                    full_power: state.full_power,
                })
            }
        }
        SessionEventKind::PlanMode | SessionEventKind::Other => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{SessionAnchorState, fold_event};
    use crate::classifier::AnchorMode;
    use crate::config::CoreConfig;
    use crate::event::{MessageView, SessionEventKind};

    #[test]
    fn pure_qa_first_turn_promotes_on_turn_end_without_deadlock() {
        let cfg = CoreConfig::default();
        let s0 = SessionAnchorState::default();
        let s1 = fold_event(
            s0,
            &SessionEventKind::UserMessage(MessageView {
                source_kind: Some("user".to_owned()),
                text: "你好！".to_owned(),
            }),
            &cfg,
        )
        .unwrap();
        assert_eq!(s1.mode, Some(AnchorMode::GeneralWeak));
        assert!(!s1.promoted);

        // Model replies in prose without calling any tool; turn ends.
        let s2 = fold_event(s1, &SessionEventKind::TurnEnd, &cfg).unwrap();
        assert_eq!(s2.mode, Some(AnchorMode::GeneralWeak));
        assert!(s2.promoted);

        // Subsequent events leave promoted state unchanged -> None.
        assert_eq!(fold_event(s2, &SessionEventKind::TurnEnd, &cfg), None);
        assert_eq!(fold_event(s2, &SessionEventKind::ToolCall, &cfg), None);
    }

    #[test]
    fn synthetic_system_reminders_never_classify_mode() {
        let cfg = CoreConfig::default();
        let s0 = SessionAnchorState::default();
        let out = fold_event(
            s0,
            &SessionEventKind::UserMessage(MessageView {
                source_kind: Some("plan-mode".to_owned()),
                text: "The user switched this session to plan mode.".to_owned(),
            }),
            &cfg,
        );
        assert_eq!(out, None);
    }

    #[test]
    fn uninterested_events_return_none() {
        let cfg = CoreConfig::default();
        let s0 = SessionAnchorState::default();
        assert_eq!(fold_event(s0, &SessionEventKind::PlanMode, &cfg), None);
        assert_eq!(fold_event(s0, &SessionEventKind::Other, &cfg), None);
        assert_eq!(fold_event(s0, &SessionEventKind::TurnEnd, &cfg), None);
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
                let event_type = event_types[rng.usize(0..event_types.len())];
                let source_kind = sources[rng.usize(0..sources.len())].map(str::to_owned);
                let text = texts[rng.usize(0..texts.len())].map(str::to_owned);
                let ev = SessionEventKind::from_parts(
                    event_type,
                    text.map(|t| MessageView {
                        source_kind,
                        text: t,
                    }),
                );
                if let Some(next) = fold_event(state, &ev, &cfg) {
                    assert_ne!(next, prev);
                    state = next;
                }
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
