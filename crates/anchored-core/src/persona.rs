//! Guardrail-preserving system prompt section planner.
//!
//! Outputs a `PromptPlan` (`persona_text` + `keep` indices) instead of
//! cloning and re-serializing `AssembledSection` objects across FFI so host-owned
//! fields (such as `replacement` or future extensions) are never dropped.

use crate::classifier::AnchorMode;

/// Canonical section name emitted by `dsh-anchored-preset`.
pub const ANCHORED_PERSONA_SECTION: &str = "anchored-persona";

const PERSONA_SPEC: &str = "You are a helpful software engineer assistant.";

const PERSONA_REACT: &str = "You are a hands-on software engineer who delivers working output fast.\n\
Execute small single-file edits directly; when 2+ independent investigations, modules, or verification tracks exist (or team mode is active), decompose and delegate bounded parallel tasks via subagent or team_task_create instead of doing everything solo in the root session. \
Keep the loop tight — produce, verify, fix — and do not build test \
harnesses, scaffolding, or ceremony the user did not ask for. \
Finish with a usable deliverable and a short summary.";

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

/// Prompt transformation plan returned to the TypeScript shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptPlan {
    pub persona_text: &'static str,
    pub keep: Vec<u32>,
}

/// Select the persona text for `mode` and `model_id`.
pub fn persona_for(mode: AnchorMode, model_id: Option<&str>) -> &'static str {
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
pub fn plan_prompt(
    mode: AnchorMode,
    promoted: bool,
    restricted: bool,
    model_id: Option<&str>,
    sections: &[SectionView],
    preserve_guardrails: bool,
    preserved_orders: &[f64],
) -> Option<PromptPlan> {
    if !promoted && !restricted {
        return None;
    }

    if sections
        .iter()
        .any(|s| s.complete == Some(true) && !is_replaceable_persona_section(&s.name))
    {
        return None;
    }

    let persona_text = persona_for(mode, model_id);
    let mut keep = Vec::new();

    if promoted {
        for (idx, section) in sections.iter().enumerate() {
            if !is_replaceable_persona_section(&section.name)
                && let Ok(index) = u32::try_from(idx)
            {
                keep.push(index);
            }
        }
        return Some(PromptPlan { persona_text, keep });
    }

    if preserve_guardrails {
        for (idx, section) in sections.iter().enumerate() {
            if !is_replaceable_persona_section(&section.name)
                && is_guardrail_section(section, preserved_orders)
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
    use super::{SectionView, persona_for, plan_prompt};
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
        let plan = plan_prompt(
            AnchorMode::PlanMode,
            false,
            true,
            Some("deepseek-v3.2"),
            &sections,
            true,
            &[500.0, 600.0, 800.0, 9900.0],
        )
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
        let plan = plan_prompt(
            AnchorMode::SpecFix,
            true,
            false,
            Some("deepseek-v3.2"),
            &sections,
            true,
            &[],
        )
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
            plan_prompt(AnchorMode::SpecFix, true, false, None, &sections, true, &[],).is_none()
        );
    }

    #[test]
    fn selects_flash_vs_pro_weak_persona() {
        let flash = persona_for(AnchorMode::GeneralWeak, Some("deepseek-v4.1-flash-1017"));
        let pro = persona_for(AnchorMode::GeneralWeak, Some("deepseek-v3.2"));
        assert!(flash.contains("Do not run environment checks"));
        assert!(!pro.contains("Do not run environment checks"));
    }
}
