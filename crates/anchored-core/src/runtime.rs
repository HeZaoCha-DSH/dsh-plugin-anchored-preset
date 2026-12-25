//! Per-session runtime state table and directive emission.
//!
//! `Runtime` owns all mutable session anchor state for one plugin Fiber.
//! It never calls back into the host: every method takes observed host facts
//! and returns a pure [`Directive`] or [`PromptPlan`] for the TypeScript shell
//! to execute, guaranteeing re-entrancy safety.

use std::collections::{HashMap, VecDeque};

use crate::catalog::{CatalogRequest, resolve_bootstrap_catalog};
use crate::classifier::{AnchorMode, classify_task, detect_full_power_intent};
use crate::config::CoreConfig;
use crate::error::CoreError;
use crate::event::{MessageView, SessionEventKind};
use crate::fsm::{SessionAnchorState, fold_event};
use crate::persona::{PromptPlan, PromptRequest, SectionView, plan_prompt};

/// Observed host facts for one agent at a decision boundary.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HostFacts {
    pub visible_tools: Vec<String>,
    pub inherited_tools: Vec<String>,
    pub plan_active: bool,
}

/// Side-effect instructions emitted by [`Runtime`] for the TypeScript shell.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Directive {
    pub release_restriction: bool,
    pub restrict_allow: Option<Vec<String>>,
    pub suppress_contexts: Option<bool>,
    pub effective_mode: Option<AnchorMode>,
    pub fallback_reason: Option<&'static str>,
    pub full_power: Option<bool>,
}

/// Result of feeding one live session event into [`Runtime::on_event`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EventOutcome {
    pub directive: Directive,
    pub needs_facts: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LiveSession {
    /// Immutable first-turn classified mode (never overwritten by transient `plan/mode` toggles).
    base_mode: AnchorMode,
    promoted: bool,
    restricted: bool,
    suppressed: bool,
    full_power: bool,
}

/// Upper bound on tracked live sessions; the oldest session is evicted first.
pub const MAX_TRACKED_SESSIONS: usize = 512;

/// Validated, self-contained anchoring runtime for one Cordis plugin Fiber.
#[derive(Debug, Clone)]
pub struct Runtime {
    config: CoreConfig,
    sessions: HashMap<String, LiveSession>,
    session_order: VecDeque<String>,
}

impl Runtime {
    /// Construct a [`Runtime`] from a validated `CoreConfig` JSON string.
    pub fn from_config_json(config_json: &str) -> Result<Self, CoreError> {
        let config = CoreConfig::from_json(config_json)?;
        Ok(Self::new(config))
    }

    /// Construct a [`Runtime`] from an already validated [`CoreConfig`].
    pub fn new(config: CoreConfig) -> Self {
        Self {
            config,
            sessions: HashMap::new(),
            session_order: VecDeque::new(),
        }
    }

    /// Borrow the resolved configuration.
    pub const fn config(&self) -> &CoreConfig {
        &self.config
    }

    /// Make room for a newly tracked session, evicting the oldest at capacity.
    ///
    /// Also drops any stale order entry for `session_id` so the tracking queue
    /// can never hold duplicates.
    fn evict_for_new_session(&mut self, session_id: &str) {
        self.session_order.retain(|tracked| tracked != session_id);
        if self.session_order.len() >= MAX_TRACKED_SESSIONS
            && let Some(oldest) = self.session_order.pop_front()
        {
            self.sessions.remove(&oldest);
        }
    }

    /// Prepare or attach a session on `agent/created`, `agent/inbox/claimed`, or HMR hydration.
    ///
    /// Idempotent: if `session_id` is already tracked, returns a no-op directive.
    pub fn prepare(
        &mut self,
        session_id: &str,
        persisted: SessionAnchorState,
        claimed: Option<&MessageView>,
        facts: &HostFacts,
    ) -> Directive {
        if self.sessions.contains_key(session_id) {
            return Directive::default();
        }

        let classified_mode = persisted.mode.or_else(|| {
            let msg = claimed?;
            if msg.source_kind.as_deref() != Some("user") {
                return None;
            }
            let trimmed = msg.text.trim();
            if trimmed.is_empty() {
                return None;
            }
            Some(classify_task(trimmed, self.config.max_classify_bytes))
        });

        let Some(base_mode) = classified_mode else {
            return Directive::default();
        };

        let intent_fp = if self.config.full_power_auto_detect {
            claimed
                .filter(|m| m.source_kind.as_deref() == Some("user"))
                .and_then(|m| detect_full_power_intent(&m.text))
        } else {
            None
        };
        let full_power = intent_fp.unwrap_or(persisted.full_power);

        let decision = resolve_bootstrap_catalog(&CatalogRequest {
            mode: base_mode,
            promoted: persisted.promoted || full_power,
            visible_tools: &facts.visible_tools,
            inherited_tools: &facts.inherited_tools,
            plan_active: facts.plan_active,
        });

        let restricted = decision.restrict_allow.is_some();
        let suppressed = !full_power
            && self.config.suppress_optional_contexts
            && (persisted.promoted || restricted);

        self.evict_for_new_session(session_id);
        self.sessions.insert(
            session_id.to_owned(),
            LiveSession {
                base_mode,
                promoted: persisted.promoted,
                restricted,
                suppressed,
                full_power,
            },
        );
        self.session_order.push_back(session_id.to_owned());

        Directive {
            release_restriction: false,
            restrict_allow: decision.restrict_allow,
            suppress_contexts: if suppressed { Some(true) } else { None },
            effective_mode: Some(decision.effective_mode),
            fallback_reason: decision.fallback_reason,
            full_power: full_power.then_some(true),
        }
    }

    /// Handle one live `session/event` for a tracked session.
    pub fn on_event(&mut self, session_id: &str, event: &SessionEventKind) -> EventOutcome {
        let Some(session) = self.sessions.get_mut(session_id) else {
            return EventOutcome::default();
        };

        if let SessionEventKind::UserMessage(msg) = event
            && self.config.full_power_auto_detect
            && msg.source_kind.as_deref() == Some("user")
            && let Some(next_fp) = detect_full_power_intent(&msg.text)
            && next_fp != session.full_power
        {
            return EventOutcome {
                directive: self.set_full_power(session_id, next_fp),
                needs_facts: false,
            };
        }

        if session.promoted {
            return EventOutcome::default();
        }
        if matches!(event, SessionEventKind::PlanMode) {
            return EventOutcome {
                directive: Directive::default(),
                needs_facts: true,
            };
        }

        let current = SessionAnchorState {
            mode: Some(session.base_mode),
            promoted: session.promoted,
            full_power: session.full_power,
        };
        let Some(next) = fold_event(current, event, &self.config) else {
            return EventOutcome::default();
        };

        if next.promoted {
            session.promoted = true;
            let was_restricted = session.restricted;
            session.restricted = false;
            let suppress_contexts = if !session.full_power
                && self.config.suppress_optional_contexts
                && !session.suppressed
            {
                session.suppressed = true;
                Some(true)
            } else {
                None
            };
            return EventOutcome {
                directive: Directive {
                    release_restriction: was_restricted,
                    restrict_allow: None,
                    suppress_contexts,
                    effective_mode: Some(session.base_mode),
                    fallback_reason: None,
                    full_power: None,
                },
                needs_facts: false,
            };
        }

        EventOutcome::default()
    }

    /// Return whether `session_id` currently runs in Full-Power mode.
    pub fn is_full_power(&self, session_id: &str) -> bool {
        self.sessions
            .get(session_id)
            .map(|s| s.full_power)
            .unwrap_or(false)
    }

    /// Toggle Full-Power mode explicitly for a tracked session (used by slash commands or intent switches).
    pub fn set_full_power(&mut self, session_id: &str, enabled: bool) -> Directive {
        let suppress_optional_contexts = self.config.suppress_optional_contexts;
        let Some(session) = self.sessions.get_mut(session_id) else {
            return Directive::default();
        };
        if session.full_power == enabled {
            return Directive::default();
        }
        session.full_power = enabled;
        let was_restricted = enabled && session.restricted;
        if was_restricted {
            session.restricted = false;
        }
        let suppress_contexts = if enabled && session.suppressed {
            session.suppressed = false;
            Some(false)
        } else if !enabled
            && suppress_optional_contexts
            && (session.promoted || session.restricted)
            && !session.suppressed
        {
            session.suppressed = true;
            Some(true)
        } else {
            None
        };
        Directive {
            release_restriction: was_restricted,
            restrict_allow: None,
            suppress_contexts,
            effective_mode: Some(session.base_mode),
            fallback_reason: None,
            full_power: Some(enabled),
        }
    }

    /// Re-evaluate Turn-1 catalog restriction after `plan/mode` changed.
    pub fn reevaluate(&mut self, session_id: &str, facts: &HostFacts) -> Directive {
        let Some(session) = self.sessions.get_mut(session_id) else {
            return Directive::default();
        };
        if session.promoted {
            return Directive::default();
        }

        let was_restricted = session.restricted;
        let decision = resolve_bootstrap_catalog(&CatalogRequest {
            mode: session.base_mode,
            promoted: session.full_power,
            visible_tools: &facts.visible_tools,
            inherited_tools: &facts.inherited_tools,
            plan_active: facts.plan_active,
        });

        session.restricted = decision.restrict_allow.is_some();

        let suppress_contexts = if self.config.suppress_optional_contexts {
            if session.restricted && !session.suppressed {
                session.suppressed = true;
                Some(true)
            } else if !session.restricted && session.suppressed {
                session.suppressed = false;
                Some(false)
            } else {
                None
            }
        } else {
            None
        };

        Directive {
            release_restriction: was_restricted,
            restrict_allow: decision.restrict_allow,
            suppress_contexts,
            effective_mode: Some(decision.effective_mode),
            fallback_reason: decision.fallback_reason,
            full_power: None,
        }
    }

    /// Mark restriction as failed open when `agent.ctx.get('tools').restrict()` threw.
    pub fn report_restrict_failed(&mut self, session_id: &str) -> Directive {
        let Some(session) = self.sessions.get_mut(session_id) else {
            return Directive::default();
        };
        session.restricted = false;
        if !session.promoted && session.suppressed {
            session.suppressed = false;
            return Directive {
                suppress_contexts: Some(false),
                ..Directive::default()
            };
        }
        Directive::default()
    }

    /// Remove a disposed session and return cleanup instructions.
    pub fn dispose_session(&mut self, session_id: &str) -> Directive {
        self.session_order.retain(|tracked| tracked != session_id);
        let Some(session) = self.sessions.remove(session_id) else {
            return Directive::default();
        };
        Directive {
            release_restriction: session.restricted,
            restrict_allow: None,
            suppress_contexts: if session.suppressed {
                Some(false)
            } else {
                None
            },
            effective_mode: None,
            fallback_reason: None,
            full_power: None,
        }
    }

    /// Compute the prompt transformation plan for `system-prompt/assemble`.
    ///
    /// Uses live `plan_active` so an active Plan Mode keeps `AnchorMode::PlanMode`
    /// persona across Turn 1 -> Turn 2+ promotion without KV-cache flips.
    pub fn assemble(
        &self,
        session_id: &str,
        model_id: Option<&str>,
        plan_active: bool,
        sections: &[SectionView],
    ) -> Option<PromptPlan> {
        let session = self.sessions.get(session_id)?;
        let active_mode = if plan_active {
            AnchorMode::PlanMode
        } else {
            session.base_mode
        };
        plan_prompt(&PromptRequest {
            mode: active_mode,
            promoted: session.promoted,
            restricted: session.restricted,
            full_power: session.full_power,
            model_id,
            sections,
            preserve_guardrails: self.config.preserve_guardrail_sections,
            preserved_orders: &self.config.preserved_section_orders,
        })
    }

    /// Clear all tracked sessions on plugin unload.
    pub fn clear(&mut self) {
        self.sessions.clear();
        self.session_order.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::{HostFacts, Runtime};
    use crate::classifier::AnchorMode;
    use crate::config::CoreConfig;
    use crate::event::{MessageView, SessionEventKind};
    use crate::fsm::SessionAnchorState;

    fn sample_facts() -> HostFacts {
        HostFacts {
            visible_tools: vec![
                "pwsh".into(),
                "read".into(),
                "edit".into(),
                "write".into(),
                "web_search".into(),
                "exit_plan_mode".into(),
            ],
            inherited_tools: vec![
                "pwsh".into(),
                "read".into(),
                "edit".into(),
                "write".into(),
                "web_search".into(),
                "exit_plan_mode".into(),
            ],
            plan_active: false,
        }
    }

    #[test]
    fn prepare_is_idempotent_and_promotes_on_turn_end() {
        let mut rt = Runtime::new(CoreConfig::default());
        let facts = sample_facts();
        let d1 = rt.prepare(
            "s1",
            SessionAnchorState::default(),
            Some(&MessageView {
                source_kind: Some("user".into()),
                text: "你好！".into(),
            }),
            &facts,
        );
        assert_eq!(
            d1.restrict_allow,
            Some(vec!["pwsh".into(), "read".into(), "web_search".into()])
        );
        assert_eq!(d1.suppress_contexts, Some(true));

        let d2 = rt.prepare("s1", SessionAnchorState::default(), None, &facts);
        assert_eq!(d2, super::Directive::default());

        let outcome = rt.on_event("s1", &SessionEventKind::TurnEnd);
        assert!(outcome.directive.release_restriction);
        assert!(!outcome.needs_facts);

        let d3 = rt.dispose_session("s1");
        assert!(!d3.release_restriction);
        assert_eq!(d3.suppress_contexts, Some(false));
    }

    #[test]
    fn plan_mode_toggle_on_and_off_restores_original_base_mode() {
        let mut rt = Runtime::new(CoreConfig::default());
        let mut facts = sample_facts();
        let _ = rt.prepare(
            "s2",
            SessionAnchorState::default(),
            Some(&MessageView {
                source_kind: Some("user".into()),
                text: "修复报错".into(),
            }),
            &facts,
        );

        let ev = rt.on_event("s2", &SessionEventKind::PlanMode);
        assert!(ev.needs_facts);

        facts.plan_active = true;
        let on = rt.reevaluate("s2", &facts);
        assert!(on.release_restriction);
        assert_eq!(on.effective_mode, Some(AnchorMode::PlanMode));
        assert_eq!(
            on.restrict_allow,
            Some(vec!["pwsh".into(), "read".into(), "exit_plan_mode".into()])
        );

        // User runs `/plan off` before Turn 1 finishes -> restores SpecFix!
        facts.plan_active = false;
        let off = rt.reevaluate("s2", &facts);
        assert!(off.release_restriction);
        assert_eq!(off.effective_mode, Some(AnchorMode::SpecFix));
        assert_eq!(
            off.restrict_allow,
            Some(vec!["pwsh".into(), "read".into(), "edit".into()])
        );
    }

    #[test]
    fn randomized_session_lifecycle_preserves_invariants() {
        let mut rng = fastrand::Rng::with_seed(0x9001_2026);
        let pool = [
            "pwsh",
            "read",
            "edit",
            "write",
            "web_search",
            "run_code",
            "scoped_tool",
        ];
        let texts = [
            "修复报错",
            "从零开发游戏",
            "你好",
            "联网搜索 https://example.com",
        ];

        for run in 0..250 {
            let mut rt = Runtime::new(CoreConfig::default());
            let sid = format!("s-{run}");
            let visible: Vec<String> = (0..rng.usize(0..10))
                .map(|_| pool[rng.usize(0..pool.len())].to_owned())
                .collect();
            let inherited: Vec<String> = (0..rng.usize(0..10))
                .map(|_| pool[rng.usize(0..pool.len())].to_owned())
                .collect();
            let mut facts = HostFacts {
                visible_tools: visible.clone(),
                inherited_tools: inherited.clone(),
                plan_active: rng.bool(),
            };
            let d = rt.prepare(
                &sid,
                SessionAnchorState::default(),
                Some(&MessageView {
                    source_kind: Some("user".into()),
                    text: texts[rng.usize(0..texts.len())].to_owned(),
                }),
                &facts,
            );
            if let Some(ref allow) = d.restrict_allow {
                assert!(!allow.is_empty());
                for t in allow {
                    assert_ne!(t, "run_code");
                    assert!(visible.contains(t));
                    assert!(inherited.contains(t));
                }
            }

            let mut promoted = false;
            for _ in 0..10 {
                let ev = match rng.usize(0..4) {
                    0 => SessionEventKind::TurnEnd,
                    1 => SessionEventKind::ToolCall,
                    2 => SessionEventKind::PlanMode,
                    _ => SessionEventKind::Other,
                };
                let out = rt.on_event(&sid, &ev);
                if promoted {
                    assert!(out.directive.restrict_allow.is_none());
                    assert!(!out.needs_facts);
                }
                if out.directive.release_restriction
                    || matches!(ev, SessionEventKind::TurnEnd | SessionEventKind::ToolCall)
                {
                    promoted = true;
                }
                if out.needs_facts {
                    facts.plan_active = rng.bool();
                    let re = rt.reevaluate(&sid, &facts);
                    if let Some(ref allow) = re.restrict_allow {
                        assert!(!allow.is_empty());
                        for t in allow {
                            assert_ne!(t, "run_code");
                            assert!(visible.contains(t));
                            assert!(inherited.contains(t));
                        }
                    }
                }
            }

            let _ = rt.dispose_session(&sid);
        }
    }

    fn assert_tracking_consistent(rt: &Runtime) {
        assert_eq!(rt.sessions.len(), rt.session_order.len());
        assert!(rt.sessions.len() <= super::MAX_TRACKED_SESSIONS);
        let mut seen = std::collections::HashSet::new();
        for id in &rt.session_order {
            assert!(rt.sessions.contains_key(id));
            assert!(
                seen.insert(id.as_str()),
                "duplicate tracked session id: {id}"
            );
        }
        for id in rt.sessions.keys() {
            assert!(seen.contains(id.as_str()));
        }
    }

    #[test]
    fn full_power_exit_restores_context_suppression_for_promoted_session() {
        let config = CoreConfig::default();
        assert!(config.suppress_optional_contexts);
        let mut rt = Runtime::new(config);
        let facts = sample_facts();
        let _ = rt.prepare(
            "s-fp",
            SessionAnchorState::default(),
            Some(&MessageView {
                source_kind: Some("user".into()),
                text: "你好！".into(),
            }),
            &facts,
        );
        let outcome = rt.on_event("s-fp", &SessionEventKind::TurnEnd);
        assert!(outcome.directive.release_restriction);

        let enter = rt.set_full_power("s-fp", true);
        assert_eq!(enter.full_power, Some(true));
        assert_eq!(enter.suppress_contexts, Some(false));
        assert!(rt.is_full_power("s-fp"));

        let leave = rt.set_full_power("s-fp", false);
        assert_eq!(leave.full_power, Some(false));
        assert_eq!(leave.suppress_contexts, Some(true));
        assert_eq!(leave.effective_mode, Some(AnchorMode::GeneralWeak));
        assert!(!rt.is_full_power("s-fp"));

        // Repeating false is a no-op: suppression was already restored on exit.
        assert_eq!(
            rt.set_full_power("s-fp", false),
            super::Directive::default()
        );
    }

    #[test]
    fn tracked_sessions_are_bounded_and_evict_oldest_fifo() {
        let mut rt = Runtime::new(CoreConfig::default());
        let facts = sample_facts();
        let claimed = MessageView {
            source_kind: Some("user".into()),
            text: "修复报错".into(),
        };

        for index in 0..600 {
            let session_id = format!("s-{index}");
            let directive = rt.prepare(
                &session_id,
                SessionAnchorState::default(),
                Some(&claimed),
                &facts,
            );
            assert!(directive.effective_mode.is_some());
            assert!(rt.sessions.len() <= super::MAX_TRACKED_SESSIONS);
        }
        assert_eq!(rt.sessions.len(), super::MAX_TRACKED_SESSIONS);
        assert_eq!(rt.session_order.len(), super::MAX_TRACKED_SESSIONS);
        assert!(!rt.sessions.contains_key("s-0"));
        assert!(!rt.sessions.contains_key("s-87"));
        assert!(rt.sessions.contains_key("s-88"));
        assert!(rt.sessions.contains_key("s-599"));
        assert_eq!(rt.session_order.front().map(String::as_str), Some("s-88"));
        assert_eq!(rt.session_order.back().map(String::as_str), Some("s-599"));
        assert_tracking_consistent(&rt);

        let _ = rt.dispose_session("s-200");
        assert_eq!(rt.sessions.len(), super::MAX_TRACKED_SESSIONS - 1);
        assert_eq!(rt.session_order.len(), super::MAX_TRACKED_SESSIONS - 1);
        assert!(!rt.session_order.iter().any(|id| id == "s-200"));
        assert_tracking_consistent(&rt);

        let _ = rt.dispose_session("s-88");
        assert_eq!(rt.sessions.len(), super::MAX_TRACKED_SESSIONS - 2);
        assert_eq!(rt.session_order.len(), super::MAX_TRACKED_SESSIONS - 2);
        assert_tracking_consistent(&rt);

        for index in 600..603 {
            let session_id = format!("s-{index}");
            let _ = rt.prepare(
                &session_id,
                SessionAnchorState::default(),
                Some(&claimed),
                &facts,
            );
            assert!(rt.sessions.len() <= super::MAX_TRACKED_SESSIONS);
        }
        assert_eq!(rt.sessions.len(), super::MAX_TRACKED_SESSIONS);
        assert_eq!(rt.session_order.len(), super::MAX_TRACKED_SESSIONS);
        assert!(!rt.sessions.contains_key("s-89"));
        assert!(rt.sessions.contains_key("s-90"));
        assert!(rt.sessions.contains_key("s-602"));
        assert_eq!(rt.session_order.front().map(String::as_str), Some("s-90"));
        assert_eq!(rt.session_order.back().map(String::as_str), Some("s-602"));
        assert_tracking_consistent(&rt);

        // Idempotent prepare of the newest session must not duplicate queue entries.
        let duplicate = rt.prepare(
            "s-602",
            SessionAnchorState::default(),
            Some(&claimed),
            &facts,
        );
        assert_eq!(duplicate, super::Directive::default());
        assert_eq!(rt.session_order.len(), super::MAX_TRACKED_SESSIONS);
        assert_eq!(rt.session_order.back().map(String::as_str), Some("s-602"));
        assert_tracking_consistent(&rt);

        rt.clear();
        assert!(rt.sessions.is_empty());
        assert!(rt.session_order.is_empty());
    }
}
