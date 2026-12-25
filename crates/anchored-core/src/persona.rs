//! Guardrail-preserving system prompt section planner.
//!
//! Outputs a `PromptPlan` (`persona_text` + `keep` indices) instead of
//! cloning and re-serializing `AssembledSection` objects across FFI so host-owned
//! fields (such as `replacement` or future extensions) are never dropped.

use crate::classifier::AnchorMode;

/// Canonical section name emitted by `dsh-anchored-preset`.
pub const ANCHORED_PERSONA_SECTION: &str = "anchored-persona";

const PERSONA_SPEC: &str = "You are a helpful software engineer assistant.\n\
Ground Turn-1 investigation immediately with native file/search tools (`read`, `glob`, `grep`, `stride_context_pack`, `stride_outline`) instead of long ungrounded speculation or spawning shell commands to read files.";

const PERSONA_REACT: &str = "You are a hands-on software engineer who delivers working output fast.\n\
Start Turn 1 by inspecting target files with native tools (`read`, `glob`, `grep`, `stride_context_pack`) before extended reasoning. Execute small single-file edits directly; when 2+ independent investigations, modules, or verification tracks exist (or team mode is active), decompose and delegate bounded parallel tasks via `subagent` or `team_task_create` instead of doing everything solo in the root session. \
Keep the loop tight — produce, verify, fix — and do not build test \
harnesses, scaffolding, or ceremony the user did not ask for. \
Finish with a usable deliverable and a short summary.";

const PERSONA_FULL_POWER: &str = "You are operating in FULL-POWER MODE (unlimited token budget, maximum rigor, zero shortcuts).\n\
Ground your first step immediately: emit concrete native reads/searches (`read`, `glob`, `grep`, `stride_context_pack`, `stride_outline`) early instead of stalling in long ungrounded pre-reasoning.\n\
Work with principal-engineer depth: trace every caller, dependency, error path, concurrency invariant, and security boundary across files; never skip verification or summarize from guesswork; delegate independent parallel multi-module tracks via bounded `subagent` / `team_task_create` scopes when beneficial; and validate end-to-end builds, types, lints, and tests before concluding.";

const PERSONA_WEAK_PRO: &str = "You are a helpful software engineer assistant.\n\
Before acting, decide the task type (build or fix) and adopt the matching \
style: build → hands-on production; fix → inspect-and-plan.";

const PERSONA_WEAK_FLASH: &str = "You are a helpful assistant.\n\
Before acting, decide the task type (build or fix) and adopt the matching \
style: build → hands-on production; fix → inspect-and-plan.\n\
Before acting, briefly review what you have already done in this session \
and continue from where you left off; do not repeat completed steps. \
Do not run environment checks (echo, whoami, uname, node --version, date) \
or exhaustive grep/glob scans.";

const PERSONA_PLAN: &str = "You are a principal software architect.\n\
Ground every design claim in actual repository files through non-mutating reads and targeted searches before proposing a decision-complete plan.";

const PERSONA_WEB_RESEARCH: &str = "You are a precise technical researcher and engineer.\n\
Verify time-sensitive facts, APIs, and URLs directly with web search/fetch tools, cite concrete sources, and synthesize a clear answer.";

const PERSONA_OFFICE_DOC: &str = "You are a document engineering specialist.\n\
Load the relevant Office skill instructions when producing or editing DOCX, PPTX, XLSX, or PDF deliverables, and visually verify rendered output when tools are available.";

const PERSONA_ORCHESTRATION: &str = "You are a lead engineering coordinator.\n\
Decompose independent workstreams cleanly across subagents or workflows, avoid overlapping write scopes, and verify integrated results before concluding.";

const PERSONA_INTERACTIVE_OPS: &str = "You are a hands-on systems and environment operator.\n\
Execute interactive terminal, worktree, or desktop operations step-by-step, observing actual state after each action before proceeding.";

/// Lightweight projection of a host `AssembledSection`.
///
/// Only `has_text` is passed across FFI instead of cloning full prompt bodies.
#[derive(Debug, Clone, PartialEq)]
pub struct SectionView {
    pub name: String,
    pub order: Option<f64>,
    pub has_text: bool,
    pub complete: Option<bool>,
    pub replacement: Option<String>,
    pub retire: Option<bool>,
}

/// Borrowed input to [`plan_prompt`].
#[derive(Debug, Clone, Copy)]
pub struct PromptRequest<'a> {
    pub mode: AnchorMode,
    pub promoted: bool,
    pub restricted: bool,
    pub full_power: bool,
    pub model_id: Option<&'a str>,
    pub sections: &'a [SectionView],
    pub preserve_guardrails: bool,
    pub preserved_orders: &'a [f64],
}

/// Prompt transformation plan returned to the TypeScript shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptPlan {
    pub persona_text: &'static str,
    pub keep: Vec<u32>,
}

/// Select the persona text for `mode`, `full_power`, and `model_id`.
pub fn persona_for(mode: AnchorMode, full_power: bool, model_id: Option<&str>) -> &'static str {
    if full_power {
        return PERSONA_FULL_POWER;
    }
    let is_flash = model_id
        .map(|id| id.to_ascii_lowercase().contains("flash"))
        .unwrap_or(false);
    match mode {
        AnchorMode::ReactBuild => PERSONA_REACT,
        AnchorMode::SpecFix => PERSONA_SPEC,
        AnchorMode::PlanMode => PERSONA_PLAN,
        AnchorMode::WebResearch => PERSONA_WEB_RESEARCH,
        AnchorMode::OfficeDoc => PERSONA_OFFICE_DOC,
        AnchorMode::Orchestration => PERSONA_ORCHESTRATION,
        AnchorMode::InteractiveOps => PERSONA_INTERACTIVE_OPS,
        AnchorMode::GeneralWeak => {
            if is_flash {
                PERSONA_WEAK_FLASH
            } else {
                PERSONA_WEAK_PRO
            }
        }
    }
}

fn is_replaceable_persona_section(name: &str) -> bool {
    name == "persona"
        || name == ANCHORED_PERSONA_SECTION
        || name.to_ascii_lowercase().contains("persona")
}

fn is_guardrail_section(section: &SectionView, preserved_orders: &[f64]) -> bool {
    if section.complete == Some(true)
        || section.retire == Some(true)
        || section.replacement.is_some()
    {
        return true;
    }
    if matches!(
        section.name.as_str(),
        "plan:policy" | "plan:status" | "team:policy"
    ) || section.name.starts_with("plan:")
        || section.name.starts_with("team:")
    {
        return true;
    }
    if let Some(order) = section.order
        && order.is_finite()
        && preserved_orders
            .iter()
            .any(|&target| (order - target).abs() < f64::EPSILON)
    {
        return true;
    }
    false
}

/// Plan which prompt sections to keep alongside `anchored-persona`.
///
/// Returns `None` when the caller should leave the upstream assembly untouched
/// (Turn-1 fail-open, or an external `complete: true` section is present).
pub fn plan_prompt(req: &PromptRequest<'_>) -> Option<PromptPlan> {
    if !req.promoted && !req.restricted && !req.full_power {
        return None;
    }

    if req
        .sections
        .iter()
        .any(|s| s.complete == Some(true) && !is_replaceable_persona_section(&s.name))
    {
        return None;
    }

    let persona_text = persona_for(req.mode, req.full_power, req.model_id);
    let mut keep = Vec::new();

    if req.promoted || req.full_power {
        for (idx, section) in req.sections.iter().enumerate() {
            if !is_replaceable_persona_section(&section.name)
                && let Ok(index) = u32::try_from(idx)
            {
                keep.push(index);
            }
        }
        return Some(PromptPlan { persona_text, keep });
    }

    if req.preserve_guardrails {
        for (idx, section) in req.sections.iter().enumerate() {
            if !is_replaceable_persona_section(&section.name)
                && is_guardrail_section(section, req.preserved_orders)
                && section.has_text
                && let Ok(index) = u32::try_from(idx)
            {
                keep.push(index);
            }
        }
    }

    Some(PromptPlan { persona_text, keep })
}

#[cfg(test)]
mod tests {
    use super::{PromptRequest, SectionView, persona_for, plan_prompt};
    use crate::classifier::AnchorMode;

    fn sample_section(name: &str, order: f64, text: &str) -> SectionView {
        SectionView {
            name: name.to_owned(),
            order: Some(order),
            has_text: !text.trim().is_empty(),
            complete: None,
            replacement: None,
            retire: None,
        }
    }

    #[test]
    fn turn_one_preserves_plan_team_ptc_and_structured_output_while_dropping_tool_clutter() {
        let sections = vec![
            sample_section("deployment:persona-prefix", 0.0, "Default coding agent"),
            sample_section("plan:policy", 500.0, "You are in plan mode."),
            sample_section("plan:status", 501.0, "Plan mode is active."),
            sample_section("ptc:only", 800.0, "Use run_code."),
            sample_section("tool:glob", 1400.0, "Use glob for files."),
            sample_section("output:schema", 9900.0, "Return JSON."),
        ];
        let plan = plan_prompt(&PromptRequest {
            mode: AnchorMode::PlanMode,
            promoted: false,
            restricted: true,
            full_power: false,
            model_id: Some("deepseek-v3.2"),
            sections: &sections,
            preserve_guardrails: true,
            preserved_orders: &[500.0, 600.0, 800.0, 9900.0],
        })
        .unwrap();
        assert_eq!(plan.keep, vec![1, 2, 3, 5]);
    }

    #[test]
    fn promoted_turn_restores_all_non_persona_sections() {
        let sections = vec![
            sample_section("harness:identity", -1000.0, "DeepSeek Harness"),
            sample_section("deployment:persona-prefix", 0.0, "Default coding agent"),
            sample_section("tool:pwsh", 1010.0, "PowerShell guidance"),
            sample_section("deployment:persona-suffix", 10200.0, ""),
        ];
        let plan = plan_prompt(&PromptRequest {
            mode: AnchorMode::SpecFix,
            promoted: true,
            restricted: false,
            full_power: false,
            model_id: Some("deepseek-v3.2"),
            sections: &sections,
            preserve_guardrails: true,
            preserved_orders: &[],
        })
        .unwrap();
        assert_eq!(plan.keep, vec![0, 2]);
    }

    #[test]
    fn external_complete_section_causes_passthrough() {
        let mut complete = sample_section("custom:full", 100.0, "Complete prompt");
        complete.complete = Some(true);
        let sections = vec![
            sample_section("deployment:persona-prefix", 0.0, "Default"),
            complete,
        ];
        assert!(
            plan_prompt(&PromptRequest {
                mode: AnchorMode::SpecFix,
                promoted: true,
                restricted: false,
                full_power: false,
                model_id: None,
                sections: &sections,
                preserve_guardrails: true,
                preserved_orders: &[],
            })
            .is_none()
        );
    }

    #[test]
    fn selects_flash_vs_pro_weak_persona_and_full_power_override() {
        let flash = persona_for(
            AnchorMode::GeneralWeak,
            false,
            Some("deepseek-v4.1-flash-1017"),
        );
        let pro = persona_for(AnchorMode::GeneralWeak, false, Some("deepseek-v3.2"));
        assert!(flash.contains("Do not run environment checks"));
        assert!(!pro.contains("Do not run environment checks"));

        let fp_persona = persona_for(AnchorMode::SpecFix, true, Some("deepseek-v3.2"));
        assert!(fp_persona.contains("FULL-POWER MODE"));

        let sections = vec![
            sample_section("deployment:persona-prefix", 0.0, "Default"),
            sample_section("tool:pwsh", 1010.0, "PowerShell guidance"),
            sample_section("output:schema", 9900.0, "Schema"),
        ];
        let fp_plan = plan_prompt(&PromptRequest {
            mode: AnchorMode::SpecFix,
            promoted: false,
            restricted: false,
            full_power: true,
            model_id: Some("deepseek-v3.2"),
            sections: &sections,
            preserve_guardrails: true,
            preserved_orders: &[9900.0],
        })
        .unwrap();
        assert!(fp_plan.persona_text.contains("FULL-POWER MODE"));
        assert_eq!(fp_plan.keep, vec![1, 2]);
    }
}
