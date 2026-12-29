//! Capability-aware first-turn bootstrap tool catalog selection.
//!
//! Enforces four safety properties:
//! 1. **Inherited-tool contract**: `tools.restrict({ allow })` in DSH requires
//!    every `allow` entry to be an inherited tool; agent-scoped tools stay
//!    visible automatically. We intersect `visible_tools` with `inherited_tools`.
//! 2. **Platform shell awareness**: detects `bash` or `pwsh` dynamically; fails
//!    open to the full catalog if neither shell is restrictable.
//! 3. **Guardrail overlay preservation**: trusts `plan_active` from
//!    `ctx.planMode.get(agent)` rather than inferring from `exit_plan_mode`,
//!    and preserves `team_task_*` / subagent controls when `team_task_list` is visible.
//! 4. **PTC & missing-tool fail-open**: never passes reserved `run_code` to
//!    `tools.restrict()`, and fails open if mandatory core tools are absent or
//!    the resulting `restrict_allow` would be empty.

use std::collections::HashSet;

use crate::classifier::AnchorMode;

/// Reserved PTC program entry that `ctx.tools.restrict()` forbids naming.
pub const RESERVED_PTC_TOOL: &str = "run_code";

const PLAN_OVERLAY_TOOLS: &[&str] = &["exit_plan_mode", "ask_user_question"];

const TEAM_OVERLAY_TOOLS: &[&str] = &[
    "team_task_create",
    "team_task_list",
    "team_task_get",
    "team_task_update",
    "subagent",
    "subagent_fork",
    "wait_agent",
    "send_message",
    "list_agents",
    "list_subagent_models",
    "workflow",
    "todo_write",
];

/// Borrowed input to [`resolve_bootstrap_catalog`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogRequest<'a> {
    pub mode: AnchorMode,
    pub promoted: bool,
    pub visible_tools: &'a [String],
    pub inherited_tools: &'a [String],
    pub plan_active: bool,
}

/// Output of [`resolve_bootstrap_catalog`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogDecision {
    /// Exact `allow` list for `agent.ctx.get('tools').restrict({ allow })`, or
    /// `None` when the full catalog must remain exposed.
    pub restrict_allow: Option<Vec<String>>,
    /// Effective mode after applying runtime `plan_active` overrides.
    pub effective_mode: AnchorMode,
    /// Diagnostic code when restriction intentionally failed open (`None` on active restriction or normal promotion).
    pub fallback_reason: Option<&'static str>,
}

/// Compute the Turn-1 bootstrap allowlist for one agent scope.
pub fn resolve_bootstrap_catalog(req: &CatalogRequest<'_>) -> CatalogDecision {
    let effective_mode = if req.plan_active {
        AnchorMode::PlanMode
    } else {
        req.mode
    };

    if req.promoted {
        return CatalogDecision {
            restrict_allow: None,
            effective_mode,
            fallback_reason: None,
        };
    }

    let visible: HashSet<&str> = req.visible_tools.iter().map(String::as_str).collect();
    let inherited: HashSet<&str> = req.inherited_tools.iter().map(String::as_str).collect();
    let restrictable: HashSet<&str> = visible.intersection(&inherited).copied().collect();

    // PTC root exposes `run_code` directly; `tools.restrict` rejects `run_code`.
    if visible.len() == 1 && visible.contains(RESERVED_PTC_TOOL) {
        return CatalogDecision {
            restrict_allow: None,
            effective_mode,
            fallback_reason: Some("ptc_root_unrestricted"),
        };
    }

    let shell_name = if restrictable.contains("bash") {
        "bash"
    } else if restrictable.contains("pwsh") {
        "pwsh"
    } else {
        return CatalogDecision {
            restrict_allow: None,
            effective_mode,
            fallback_reason: Some("missing_platform_shell"),
        };
    };

    let (required_extra, optional): (&[&str], &[&str]) = match effective_mode {
        AnchorMode::SpecFix => (&["read", "edit"], &["apply_patch"]),
        AnchorMode::ReactBuild => (&["read", "write"], &["apply_patch"]),
        AnchorMode::GeneralWeak => (&["read"], &["web_search", "web_fetch", "anysearch_search"]),
        AnchorMode::PlanMode => (
            &["read"],
            &["glob", "grep", "ask_user_question", "exit_plan_mode"],
        ),
        AnchorMode::WebResearch => (
            &["read"],
            &[
                "web_search",
                "web_fetch",
                "anysearch_search",
                "anysearch_batch_search",
                "write",
                "ask_user_question",
            ],
        ),
        AnchorMode::OfficeDoc => (
            &["read", "write"],
            &[
                "edit",
                "apply_patch",
                "skill",
                "document_render",
                "document_convert",
                "document_recalculate",
                "office_render",
                "office_convert",
                "office_recalculate",
                "present",
                "present_deliverables",
                "read_image",
            ],
        ),
        AnchorMode::Orchestration => (
            &["read"],
            &[
                "subagent",
                "subagent_fork",
                "list_subagent_models",
                "wait_agent",
                "send_message",
                "list_agents",
                "workflow",
                "ralph",
                "todo_write",
            ],
        ),
        AnchorMode::InteractiveOps => (
            &["read"],
            &[
                "edit",
                "write",
                "apply_patch",
                "terminal_open",
                "terminal_send",
                "terminal_signal",
                "terminal_create",
                "terminal_write",
                "terminal_read",
                "terminal_list",
                "terminal_close",
                "user_terminal_list",
                "user_terminal_read",
                "cua",
                "cua_run_code",
                "computer_use",
                "enter_worktree",
                "exit_worktree",
                "worktree_create",
                "worktree_enter",
                "worktree_list",
                "worktree_status",
                "worktree_doctor",
                "worktree_env_sync",
                "worktree_prune",
                "worktree_remove",
                "read_image",
            ],
        ),
    };

    if !required_extra.iter().all(|t| restrictable.contains(t)) {
        return CatalogDecision {
            restrict_allow: None,
            effective_mode,
            fallback_reason: Some("missing_required_core_tool"),
        };
    }

    // Specialized anchors must find at least one domain capability tool;
    // otherwise fail open so MCP or custom plugin tools remain visible.
    let domain_check: Option<&[&str]> = match effective_mode {
        AnchorMode::WebResearch => Some(&[
            "web_search",
            "web_fetch",
            "anysearch_search",
            "anysearch_batch_search",
        ]),
        AnchorMode::Orchestration => Some(&["subagent", "subagent_fork", "workflow", "ralph"]),
        AnchorMode::InteractiveOps => Some(&[
            "terminal_open",
            "terminal_create",
            "cua",
            "cua_run_code",
            "computer_use",
            "enter_worktree",
            "worktree_create",
            "worktree_enter",
        ]),
        _ => None,
    };
    if let Some(expected_any) = domain_check
        && !expected_any.iter().any(|tool| visible.contains(tool))
    {
        return CatalogDecision {
            restrict_allow: None,
            effective_mode,
            fallback_reason: Some("missing_domain_capability_tool"),
        };
    }

    let inferred_team = visible.contains("team_task_list") || visible.contains("team_task_create");
    let mut selected = Vec::new();
    let mut seen: HashSet<&'static str> = HashSet::new();
    let mut push_if_restrictable = |candidate: &'static str| {
        if candidate != RESERVED_PTC_TOOL
            && restrictable.contains(candidate)
            && seen.insert(candidate)
        {
            selected.push(candidate.to_owned());
        }
    };

    push_if_restrictable(shell_name);
    for &tool in required_extra {
        push_if_restrictable(tool);
    }
    for &tool in optional {
        push_if_restrictable(tool);
    }
    if req.plan_active {
        for &tool in PLAN_OVERLAY_TOOLS {
            push_if_restrictable(tool);
        }
    }
    if inferred_team {
        for &tool in TEAM_OVERLAY_TOOLS {
            push_if_restrictable(tool);
        }
    }

    if selected.is_empty() {
        return CatalogDecision {
            restrict_allow: None,
            effective_mode,
            fallback_reason: Some("empty_restrict_allow"),
        };
    }

    CatalogDecision {
        restrict_allow: Some(selected),
        effective_mode,
        fallback_reason: None,
    }
}

#[cfg(test)]
mod tests {
    use super::{CatalogRequest, RESERVED_PTC_TOOL, resolve_bootstrap_catalog};
    use crate::classifier::AnchorMode;

    fn standard_win_tools() -> Vec<String> {
        [
            "pwsh",
            "read",
            "write",
            "edit",
            "glob",
            "grep",
            "web_search",
            "web_fetch",
            "skill",
            "office_render",
            "subagent",
            "subagent_fork",
            "list_subagent_models",
            "wait_agent",
            "workflow",
            "ralph",
            "ask_user_question",
            "todo_write",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    }

    #[test]
    fn windows_pwsh_spec_and_react_keep_minimal_surface() {
        let tools = standard_win_tools();
        let spec = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::SpecFix,
            promoted: false,
            visible_tools: &tools,
            inherited_tools: &tools,
            plan_active: false,
        });
        assert_eq!(
            spec.restrict_allow,
            Some(vec![
                "pwsh".to_owned(),
                "read".to_owned(),
                "edit".to_owned()
            ])
        );

        let react = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::ReactBuild,
            promoted: false,
            visible_tools: &tools,
            inherited_tools: &tools,
            plan_active: false,
        });
        assert_eq!(
            react.restrict_allow,
            Some(vec![
                "pwsh".to_owned(),
                "read".to_owned(),
                "write".to_owned()
            ])
        );
    }

    #[test]
    fn retains_exit_plan_mode_from_global_inclusion_when_active_and_omits_agent_local_tools() {
        let mut inherited = standard_win_tools();
        inherited.push("exit_plan_mode".to_owned());
        let mut visible_inactive = standard_win_tools();
        visible_inactive.push("agent_local_helper".to_owned());

        let decision = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::ReactBuild,
            promoted: false,
            visible_tools: &visible_inactive,
            inherited_tools: &inherited,
            plan_active: false,
        });
        assert_eq!(decision.effective_mode, AnchorMode::ReactBuild);
        let allow = decision.restrict_allow.unwrap();
        assert!(!allow.contains(&"exit_plan_mode".to_owned()));
        assert!(!allow.contains(&"agent_local_helper".to_owned()));

        let mut visible_active = visible_inactive;
        visible_active.push("exit_plan_mode".to_owned());
        let plan_decision = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::ReactBuild,
            promoted: false,
            visible_tools: &visible_active,
            inherited_tools: &inherited,
            plan_active: true,
        });
        assert_eq!(plan_decision.effective_mode, AnchorMode::PlanMode);
        let plan_allow = plan_decision.restrict_allow.unwrap();
        assert!(plan_allow.contains(&"exit_plan_mode".to_owned()));
        assert!(plan_allow.contains(&"ask_user_question".to_owned()));
        assert!(!plan_allow.contains(&"agent_local_helper".to_owned()));
    }

    #[test]
    fn fails_open_when_domain_tools_come_from_mcp_instead_of_builtins() {
        let tools = vec![
            "pwsh".to_owned(),
            "read".to_owned(),
            "mcp__playwright__navigate".to_owned(),
        ];
        let decision = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::InteractiveOps,
            promoted: false,
            visible_tools: &tools,
            inherited_tools: &tools,
            plan_active: false,
        });
        assert_eq!(decision.restrict_allow, None);
        assert_eq!(
            decision.fallback_reason,
            Some("missing_domain_capability_tool")
        );
    }

    #[test]
    fn includes_dsh_03_document_tools_and_apply_patch_when_restrictable() {
        let mut tools = standard_win_tools();
        tools.extend([
            "apply_patch".to_owned(),
            "document_render".to_owned(),
            "document_convert".to_owned(),
            "document_recalculate".to_owned(),
        ]);

        let spec = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::SpecFix,
            promoted: false,
            visible_tools: &tools,
            inherited_tools: &tools,
            plan_active: false,
        });
        assert_eq!(
            spec.restrict_allow,
            Some(vec![
                "pwsh".to_owned(),
                "read".to_owned(),
                "edit".to_owned(),
                "apply_patch".to_owned(),
            ])
        );

        let office = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::OfficeDoc,
            promoted: false,
            visible_tools: &tools,
            inherited_tools: &tools,
            plan_active: false,
        });
        let allow = office.restrict_allow.unwrap();
        assert!(allow.contains(&"apply_patch".to_owned()));
        assert!(allow.contains(&"document_render".to_owned()));
        assert!(allow.contains(&"document_convert".to_owned()));
        assert!(allow.contains(&"document_recalculate".to_owned()));
        assert!(allow.contains(&"office_render".to_owned()));
    }

    #[test]
    fn retains_dsh_03_live_present_terminal_and_worktree_tools() {
        let tools: Vec<String> = [
            "pwsh",
            "read",
            "write",
            "apply_patch",
            "present",
            "terminal_open",
            "terminal_send",
            "terminal_signal",
            "enter_worktree",
            "exit_worktree",
            "web_search",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();

        let office = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::OfficeDoc,
            promoted: false,
            visible_tools: &tools,
            inherited_tools: &tools,
            plan_active: false,
        })
        .restrict_allow
        .unwrap();
        assert!(office.contains(&"present".to_owned()));
        assert!(!office.contains(&"web_search".to_owned()));

        let ops = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::InteractiveOps,
            promoted: false,
            visible_tools: &tools,
            inherited_tools: &tools,
            plan_active: false,
        })
        .restrict_allow
        .unwrap();
        for expected in [
            "terminal_open",
            "terminal_send",
            "terminal_signal",
            "enter_worktree",
            "exit_worktree",
        ] {
            assert!(ops.contains(&expected.to_owned()), "missing {expected}");
        }
        assert!(!ops.contains(&"web_search".to_owned()));
    }

    #[test]
    fn retains_team_task_tools_when_inferred_from_create_or_send_message() {
        let tools: Vec<String> = [
            "pwsh",
            "read",
            "write",
            "team_task_create",
            "team_task_get",
            "team_task_update",
            "send_message",
            "web_search",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();

        let decision = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::ReactBuild,
            promoted: false,
            visible_tools: &tools,
            inherited_tools: &tools,
            plan_active: false,
        })
        .restrict_allow
        .unwrap();
        for expected in [
            "team_task_create",
            "team_task_get",
            "team_task_update",
            "send_message",
        ] {
            assert!(
                decision.contains(&expected.to_owned()),
                "missing {expected}"
            );
        }
        assert!(!decision.contains(&"web_search".to_owned()));

        // Standalone `send_message` from `tool-subagent-control` (without `team_task_*`)
        // must NOT false-trigger team overlay tools on ordinary SpecFix Turn-1 prompts.
        let non_team_tools: Vec<String> = [
            "pwsh",
            "read",
            "edit",
            "send_message",
            "subagent",
            "wait_agent",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let non_team = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::SpecFix,
            promoted: false,
            visible_tools: &non_team_tools,
            inherited_tools: &non_team_tools,
            plan_active: false,
        })
        .restrict_allow
        .unwrap();
        assert_eq!(non_team, vec!["pwsh", "read", "edit"]);
    }

    #[test]
    fn exposes_web_and_anysearch_tools_for_web_research_and_general_weak_only() {
        let tools: Vec<String> = [
            "pwsh",
            "read",
            "edit",
            "write",
            "web_search",
            "web_fetch",
            "anysearch_search",
            "anysearch_batch_search",
            "subagent",
            "run_code",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();

        let web = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::WebResearch,
            promoted: false,
            visible_tools: &tools,
            inherited_tools: &tools,
            plan_active: false,
        })
        .restrict_allow
        .unwrap();
        for expected in [
            "pwsh",
            "read",
            "web_search",
            "web_fetch",
            "anysearch_search",
            "anysearch_batch_search",
            "write",
        ] {
            assert!(web.contains(&expected.to_owned()), "web missing {expected}");
        }
        assert!(!web.contains(&"edit".to_owned()));
        assert!(!web.contains(&"subagent".to_owned()));
        assert!(!web.contains(&"run_code".to_owned()));

        let weak = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::GeneralWeak,
            promoted: false,
            visible_tools: &tools,
            inherited_tools: &tools,
            plan_active: false,
        })
        .restrict_allow
        .unwrap();
        assert_eq!(
            weak,
            vec![
                "pwsh",
                "read",
                "web_search",
                "web_fetch",
                "anysearch_search"
            ]
        );

        let spec = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::SpecFix,
            promoted: false,
            visible_tools: &tools,
            inherited_tools: &tools,
            plan_active: false,
        })
        .restrict_allow
        .unwrap();
        assert!(!spec.contains(&"web_search".to_owned()));
        assert!(!spec.contains(&"anysearch_search".to_owned()));

        let react = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::ReactBuild,
            promoted: false,
            visible_tools: &tools,
            inherited_tools: &tools,
            plan_active: false,
        })
        .restrict_allow
        .unwrap();
        assert!(!react.contains(&"web_search".to_owned()));
        assert!(!react.contains(&"anysearch_search".to_owned()));
    }

    #[test]
    fn allowlist_is_always_strict_subset_of_visible_and_inherited_and_excludes_run_code() {
        let mut rng = fastrand::Rng::with_seed(0xCA7A_2026);
        let pool = [
            "bash",
            "pwsh",
            "read",
            "write",
            "edit",
            "glob",
            "web_search",
            "subagent",
            "exit_plan_mode",
            "team_task_list",
            "run_code",
            "agent_scoped_only",
        ];
        let modes = [
            AnchorMode::GeneralWeak,
            AnchorMode::SpecFix,
            AnchorMode::ReactBuild,
            AnchorMode::PlanMode,
            AnchorMode::WebResearch,
            AnchorMode::OfficeDoc,
            AnchorMode::Orchestration,
            AnchorMode::InteractiveOps,
        ];

        for _ in 0..1000 {
            let v_len = rng.usize(0..16);
            let visible: Vec<String> = (0..v_len)
                .map(|_| pool[rng.usize(0..pool.len())].to_owned())
                .collect();
            let i_len = rng.usize(0..16);
            let inherited: Vec<String> = (0..i_len)
                .map(|_| pool[rng.usize(0..pool.len())].to_owned())
                .collect();
            let promoted = rng.bool();
            let plan_active = rng.bool();
            let mode = modes[rng.usize(0..modes.len())];
            let decision = resolve_bootstrap_catalog(&CatalogRequest {
                mode,
                promoted,
                visible_tools: &visible,
                inherited_tools: &inherited,
                plan_active,
            });
            if promoted {
                assert!(decision.restrict_allow.is_none());
            }
            if let Some(allow) = decision.restrict_allow {
                assert!(!allow.is_empty());
                for item in &allow {
                    assert_ne!(item, RESERVED_PTC_TOOL);
                    assert!(visible.contains(item));
                    assert!(inherited.contains(item));
                }
            }
        }
    }
}
