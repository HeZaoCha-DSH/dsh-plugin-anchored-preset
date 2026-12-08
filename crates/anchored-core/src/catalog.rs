//! Capability-aware first-turn bootstrap tool catalog selection.
//!
//! Enforces four safety properties:
//! 1. **Inherited-tool contract**: `tools.restrict({ allow })` in DSH requires
//!    every `allow` entry to be an inherited (global) tool; agent-scoped tools
//!    and inclusions stay visible automatically. We intersect `visible_tools`
//!    with `inherited_tools` before building `restrict_allow`.
//! 2. **Platform shell awareness**: detects `bash` or `pwsh` dynamically; fails
//!    open to the full catalog if neither shell is restrictable.
//! 3. **Guardrail overlay preservation**: trusts `plan_active` from
//!    `ctx.planMode.get(agent)` rather than inferring from `exit_plan_mode`,
//!    and preserves `team_task_*` / subagent controls when `team_task_list` is visible.
//! 4. **PTC & missing-tool fail-open**: never passes reserved `run_code` to
//!    `tools.restrict()`, and fails open if mandatory core tools are absent or
//!    the resulting `restrict_allow` would be empty.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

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
];

/// Input to [`resolve_bootstrap_catalog`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogRequest {
    pub mode: AnchorMode,
    pub promoted: bool,
    pub visible_tools: Vec<String>,
    pub inherited_tools: Vec<String>,
    #[serde(default)]
    pub plan_active: bool,
}

/// Output of [`resolve_bootstrap_catalog`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogDecision {
    /// Exact `allow` list for `agent.ctx.tools.restrict({ allow })`, or
    /// `None` when the full catalog must remain exposed.
    pub restrict_allow: Option<Vec<String>>,
    /// Effective mode after applying runtime `plan_active` overrides.
    pub effective_mode: AnchorMode,
    /// Detected platform shell (`"bash"` or `"pwsh"`), if restrictable.
    pub shell: Option<String>,
    /// Diagnostic code when restriction intentionally failed open (`None` on active restriction or normal promotion).
    pub fallback_reason: Option<&'static str>,
}

/// Compute the Turn-1 bootstrap allowlist for one agent scope.
pub fn resolve_bootstrap_catalog(req: &CatalogRequest) -> CatalogDecision {
    let visible: HashSet<&str> = req.visible_tools.iter().map(String::as_str).collect();
    let inherited: HashSet<&str> = req.inherited_tools.iter().map(String::as_str).collect();
    let restrictable: HashSet<&str> = visible.intersection(&inherited).copied().collect();

    let inferred_plan = req.plan_active;
    let inferred_team = visible.contains("team_task_list");
    let effective_mode = if inferred_plan {
        AnchorMode::PlanMode
    } else {
        req.mode
    };
    let shell = if restrictable.contains("bash") {
        Some("bash".to_owned())
    } else if restrictable.contains("pwsh") {
        Some("pwsh".to_owned())
    } else {
        None
    };

    if req.promoted {
        return CatalogDecision {
            restrict_allow: None,
            effective_mode,
            shell,
            fallback_reason: None,
        };
    }

    // PTC root exposes `run_code` directly; `tools.restrict` rejects `run_code`.
    if visible.len() == 1 && visible.contains(RESERVED_PTC_TOOL) {
        return CatalogDecision {
            restrict_allow: None,
            effective_mode,
            shell,
            fallback_reason: Some("ptc_root_unrestricted"),
        };
    }

    let Some(shell_name) = shell.as_deref() else {
        return CatalogDecision {
            restrict_allow: None,
            effective_mode,
            shell: None,
            fallback_reason: Some("missing_platform_shell"),
        };
    };

    let (required, optional): (Vec<&str>, Vec<&str>) = match effective_mode {
        AnchorMode::SpecFix => (vec![shell_name, "read", "edit"], vec![]),
        AnchorMode::ReactBuild => (vec![shell_name, "read", "write"], vec![]),
        AnchorMode::GeneralWeak => (vec![shell_name, "read"], vec![]),
        AnchorMode::PlanMode => (
            vec![shell_name, "read"],
            vec!["glob", "grep", "ask_user_question", "exit_plan_mode"],
        ),
        AnchorMode::WebResearch => (
            vec![shell_name, "read"],
            vec!["web_search", "web_fetch", "write", "ask_user_question"],
        ),
        AnchorMode::OfficeDoc => (
            vec![shell_name, "read", "write"],
            vec![
                "edit",
                "skill",
                "office_render",
                "office_convert",
                "office_recalc",
                "present_deliverables",
                "read_image",
            ],
        ),
        AnchorMode::Orchestration => (
            vec![shell_name, "read"],
            vec![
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
            vec![shell_name, "read"],
            vec![
                "edit",
                "write",
                "terminal_create",
                "terminal_write",
                "terminal_read",
                "terminal_list",
                "terminal_close",
                "cua",
                "computer_use",
                "worktree_create",
                "worktree_list",
                "worktree_remove",
                "read_image",
            ],
        ),
    };

    if !required.iter().all(|tool| restrictable.contains(tool)) {
        return CatalogDecision {
            restrict_allow: None,
            effective_mode,
            shell,
            fallback_reason: Some("missing_required_core_tool"),
        };
    }

    // Specialized anchors must actually find at least one domain capability tool;
    // otherwise fail open so MCP or custom plugin tools providing that capability remain visible.
    let domain_check: Option<&[&str]> = match effective_mode {
        AnchorMode::WebResearch => Some(&["web_search", "web_fetch"]),
        AnchorMode::Orchestration => Some(&["subagent", "subagent_fork", "workflow", "ralph"]),
        AnchorMode::InteractiveOps => {
            Some(&["terminal_create", "cua", "computer_use", "worktree_create"])
        }
        _ => None,
    };
    if let Some(expected_any) = domain_check
        && !expected_any.iter().any(|tool| visible.contains(tool))
    {
        return CatalogDecision {
            restrict_allow: None,
            effective_mode,
            shell,
            fallback_reason: Some("missing_domain_capability_tool"),
        };
    }

    let mut selected = Vec::new();
    let mut seen = HashSet::new();
    let mut push_if_restrictable = |candidate: &str| {
        if candidate != RESERVED_PTC_TOOL
            && restrictable.contains(candidate)
            && seen.insert(candidate.to_owned())
        {
            selected.push(candidate.to_owned());
        }
    };

    for tool in required {
        push_if_restrictable(tool);
    }
    for tool in optional {
        push_if_restrictable(tool);
    }
    if inferred_plan {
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
            shell,
            fallback_reason: Some("empty_restrict_allow"),
        };
    }

    CatalogDecision {
        restrict_allow: Some(selected),
        effective_mode,
        shell,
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
            visible_tools: tools.clone(),
            inherited_tools: tools.clone(),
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
            visible_tools: tools.clone(),
            inherited_tools: tools,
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
    fn excludes_agent_scoped_tools_from_allowlist_and_ignores_exit_plan_mode_when_inactive() {
        let inherited = standard_win_tools();
        let mut visible = inherited.clone();
        visible.push("exit_plan_mode".to_owned());
        visible.push("agent_local_helper".to_owned());

        // plan_active is false -> exit_plan_mode presence must NOT force PlanMode.
        let decision = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::ReactBuild,
            promoted: false,
            visible_tools: visible.clone(),
            inherited_tools: inherited.clone(),
            plan_active: false,
        });
        assert_eq!(decision.effective_mode, AnchorMode::ReactBuild);
        let allow = decision.restrict_allow.unwrap();
        assert!(!allow.contains(&"exit_plan_mode".to_owned()));
        assert!(!allow.contains(&"agent_local_helper".to_owned()));

        // When plan_active is true and exit_plan_mode is agent-scoped (not in inherited),
        // it is omitted from restrict_allow (the agent scope keeps it visible automatically).
        let plan_decision = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::ReactBuild,
            promoted: false,
            visible_tools: visible,
            inherited_tools: inherited,
            plan_active: true,
        });
        assert_eq!(plan_decision.effective_mode, AnchorMode::PlanMode);
        let plan_allow = plan_decision.restrict_allow.unwrap();
        assert!(!plan_allow.contains(&"exit_plan_mode".to_owned()));
        assert!(plan_allow.contains(&"ask_user_question".to_owned()));
        assert!(plan_allow.contains(&"glob".to_owned()));
        assert!(plan_allow.contains(&"grep".to_owned()));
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
            visible_tools: tools.clone(),
            inherited_tools: tools,
            plan_active: false,
        });
        assert_eq!(decision.restrict_allow, None);
        assert_eq!(
            decision.fallback_reason,
            Some("missing_domain_capability_tool")
        );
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
                visible_tools: visible.clone(),
                inherited_tools: inherited.clone(),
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
