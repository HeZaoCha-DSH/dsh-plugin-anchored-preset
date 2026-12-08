//! Capability-aware first-turn bootstrap tool catalog selection.
//!
//! Enforces three safety properties:
//! 1. **Platform shell awareness**: detects `bash` or `pwsh` dynamically; fails
//!    open to the full catalog if neither shell is registered.
//! 2. **Guardrail overlay preservation**: never masks `exit_plan_mode` /
//!    `ask_user_question` when Plan Mode is active, and never masks `team_task_*`
//!    / subagent controls when Agent Team mode is active.
//! 3. **PTC & missing-tool fail-open**: never passes reserved `run_code` to
//!    `tools.restrict()`, and fails open if mandatory core tools for the anchor
//!    are absent from the agent's inherited scope.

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
    pub available_tools: Vec<String>,
    #[serde(default)]
    pub plan_active: bool,
    #[serde(default)]
    pub team_active: bool,
}

/// Output of [`resolve_bootstrap_catalog`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogDecision {
    /// Exact `allow` list for `agent.ctx.get('tools').restrict({ allow })`, or
    /// `None` when the full catalog must remain exposed.
    pub restrict_allow: Option<Vec<String>>,
    /// Effective mode after applying runtime `plan_active` overrides.
    pub effective_mode: AnchorMode,
    /// Detected platform shell (`"bash"` or `"pwsh"`), if present.
    pub shell: Option<String>,
    /// Diagnostic code when restriction intentionally failed open (`None` on active restriction or normal promotion).
    pub fallback_reason: Option<String>,
}

/// Compute the Turn-1 bootstrap allowlist for one agent scope.
pub fn resolve_bootstrap_catalog(req: &CatalogRequest) -> CatalogDecision {
    let available: HashSet<&str> = req.available_tools.iter().map(String::as_str).collect();
    let inferred_plan = req.plan_active || available.contains("exit_plan_mode");
    let inferred_team = req.team_active || available.contains("team_task_list");
    let effective_mode = if inferred_plan {
        AnchorMode::PlanMode
    } else {
        req.mode
    };
    let shell = if available.contains("bash") {
        Some("bash".to_owned())
    } else if available.contains("pwsh") {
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
    if available.len() == 1 && available.contains(RESERVED_PTC_TOOL) {
        return CatalogDecision {
            restrict_allow: None,
            effective_mode,
            shell,
            fallback_reason: Some("ptc_root_unrestricted".to_owned()),
        };
    }

    let Some(shell_name) = shell.as_deref() else {
        return CatalogDecision {
            restrict_allow: None,
            effective_mode,
            shell: None,
            fallback_reason: Some("missing_platform_shell".to_owned()),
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

    if !required.iter().all(|tool| available.contains(tool)) {
        return CatalogDecision {
            restrict_allow: None,
            effective_mode,
            shell,
            fallback_reason: Some("missing_required_core_tool".to_owned()),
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
        && !expected_any.iter().any(|tool| available.contains(tool))
    {
        return CatalogDecision {
            restrict_allow: None,
            effective_mode,
            shell,
            fallback_reason: Some("missing_domain_capability_tool".to_owned()),
        };
    }

    let mut selected = Vec::new();
    let mut seen = HashSet::new();
    let mut push_if_available = |candidate: &str| {
        if candidate != RESERVED_PTC_TOOL
            && available.contains(candidate)
            && seen.insert(candidate.to_owned())
        {
            selected.push(candidate.to_owned());
        }
    };

    for tool in required {
        push_if_available(tool);
    }
    for tool in optional {
        push_if_available(tool);
    }
    if inferred_plan {
        for &tool in PLAN_OVERLAY_TOOLS {
            push_if_available(tool);
        }
    }
    if inferred_team {
        for &tool in TEAM_OVERLAY_TOOLS {
            push_if_available(tool);
        }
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
    fn windows_pwsh_spec_and_react_keep_minimal_xiaobright_surface() {
        let spec = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::SpecFix,
            promoted: false,
            available_tools: standard_win_tools(),
            plan_active: false,
            team_active: false,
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
            available_tools: standard_win_tools(),
            plan_active: false,
            team_active: false,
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
    fn active_plan_mode_retains_exit_plan_mode_and_search_tools() {
        let mut tools = standard_win_tools();
        tools.push("exit_plan_mode".to_owned());
        let decision = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::ReactBuild,
            promoted: false,
            available_tools: tools,
            plan_active: true,
            team_active: false,
        });
        assert_eq!(decision.effective_mode, AnchorMode::PlanMode);
        let allow = decision.restrict_allow.unwrap();
        assert!(allow.contains(&"exit_plan_mode".to_owned()));
        assert!(allow.contains(&"ask_user_question".to_owned()));
        assert!(allow.contains(&"glob".to_owned()));
        assert!(allow.contains(&"grep".to_owned()));
    }

    #[test]
    fn fails_open_when_domain_tools_come_from_mcp_instead_of_builtins() {
        // User asks for interactive browser/computer ops, only MCP tools + pwsh/read exist.
        let tools = vec![
            "pwsh".to_owned(),
            "read".to_owned(),
            "mcp__playwright__navigate".to_owned(),
        ];
        let decision = resolve_bootstrap_catalog(&CatalogRequest {
            mode: AnchorMode::InteractiveOps,
            promoted: false,
            available_tools: tools,
            plan_active: false,
            team_active: false,
        });
        assert_eq!(decision.restrict_allow, None);
        assert_eq!(
            decision.fallback_reason.as_deref(),
            Some("missing_domain_capability_tool")
        );
    }

    #[test]
    fn allowlist_is_always_strict_subset_of_available_and_excludes_run_code() {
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
            let len = rng.usize(0..16);
            let avail_strings: Vec<String> = (0..len)
                .map(|_| pool[rng.usize(0..pool.len())].to_owned())
                .collect();
            let promoted = rng.bool();
            let plan_active = rng.bool();
            let team_active = rng.bool();
            let mode = modes[rng.usize(0..modes.len())];
            let decision = resolve_bootstrap_catalog(&CatalogRequest {
                mode,
                promoted,
                available_tools: avail_strings.clone(),
                plan_active,
                team_active,
            });
            if promoted {
                assert!(decision.restrict_allow.is_none());
            }
            if let Some(allow) = decision.restrict_allow {
                assert!(!allow.is_empty());
                for item in &allow {
                    assert_ne!(item, RESERVED_PTC_TOOL);
                    assert!(avail_strings.contains(item));
                }
            }
        }
    }
}
