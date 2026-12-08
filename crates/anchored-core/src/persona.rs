//! Guardrail-preserving system prompt section synthesizer.
//!
//! Fixes a subtle bug in legacy `dsh-anchored-standard`: on Turn 1, replacing
//! `sections` with `[{ name: 'anchored-persona', text }]` silently erased
//! `plan:policy`, `plan:status`, `team:policy`, `complete` sections, and
//! `retire` notices. Here, mandatory collaboration guardrails and retirement
//! notices are always retained with their canonical `order`.

use serde::{Deserialize, Serialize};

use crate::classifier::AnchorMode;

/// Canonical section name emitted by `@harnessagent/anchored-preset`.
pub const ANCHORED_PERSONA_SECTION: &str = "anchored-persona";

const PERSONA_SPEC: &str = "You are a helpful software engineer assistant.";

const PERSONA_REACT: &str = "You are a hands-on software engineer who delivers working output fast.\n\
Work directly: write or edit code, then verify it by reading and running. \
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

/// Serializable mirror of DeepSeek Harness `AssembledSection`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptSectionItem {
    pub name: String,
    #[serde(default)]
    pub order: f64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interpolate: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub complete: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retire: Option<bool>,
}

/// Request sent to [`assemble_prompt_sections`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptAssembleRequest {
    pub mode: AnchorMode,
    pub promoted: bool,
    pub restricted: bool,
    #[serde(default)]
    pub model_id: Option<String>,
    pub sections: Vec<PromptSectionItem>,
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

fn is_guardrail_section(section: &PromptSectionItem) -> bool {
    if section.complete == Some(true) || section.retire == Some(true) {
        return true;
    }
    matches!(
        section.name.as_str(),
        "plan:policy" | "plan:status" | "team:policy"
    ) || section.name.starts_with("plan:")
        || section.name.starts_with("team:")
}

/// Transform assembled prompt sections according to the session's anchor state.
pub fn assemble_prompt_sections(
    req: &PromptAssembleRequest,
    preserve_guardrails: bool,
) -> Vec<PromptSectionItem> {
    // If Turn 1 failed open (not promoted and not restricted), keep the full
    // upstream prompt untouched so tool guidance matches the full catalog.
    if !req.promoted && !req.restricted {
        return req.sections.clone();
    }

    // If another plugin registered an explicit `complete: true` section, honour
    // DSH's contract (SystemPrompt restores complete sections after waterfall).
    if req
        .sections
        .iter()
        .any(|s| s.complete == Some(true) && !is_replaceable_persona_section(&s.name))
    {
        return req.sections.clone();
    }

    let persona_section = PromptSectionItem {
        name: ANCHORED_PERSONA_SECTION.to_owned(),
        order: 0.0,
        text: persona_for(req.mode, req.model_id.as_deref()).to_owned(),
        interpolate: Some(false),
        complete: None,
        replacement: None,
        retire: None,
    };

    if req.promoted {
        let mut out = Vec::with_capacity(req.sections.len() + 1);
        out.push(persona_section);
        for section in &req.sections {
            if !is_replaceable_persona_section(&section.name) {
                out.push(section.clone());
            }
        }
        return out;
    }

    // Unpromoted & restricted (Turn 1 active bootstrap): emit the clean task
    // persona plus any active guardrail / retirement sections.
    let mut out = vec![persona_section];
    if preserve_guardrails {
        for section in &req.sections {
            if !is_replaceable_persona_section(&section.name)
                && is_guardrail_section(section)
                && !section.text.trim().is_empty()
            {
                out.push(section.clone());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{
        ANCHORED_PERSONA_SECTION, PromptAssembleRequest, PromptSectionItem,
        assemble_prompt_sections, persona_for,
    };
    use crate::classifier::AnchorMode;

    fn sample_section(name: &str, order: f64, text: &str) -> PromptSectionItem {
        PromptSectionItem {
            name: name.to_owned(),
            order,
            text: text.to_owned(),
            interpolate: None,
            complete: None,
            replacement: None,
            retire: None,
        }
    }

    #[test]
    fn turn_one_preserves_plan_and_team_guardrails_while_dropping_tool_clutter() {
        let sections = vec![
            sample_section("deployment:persona-prefix", 0.0, "Default coding agent"),
            sample_section("plan:policy", 500.0, "You are in plan mode."),
            sample_section("plan:status", 501.0, "Plan mode is active."),
            sample_section("tool:glob", 1400.0, "Use glob for files."),
        ];
        let out = assemble_prompt_sections(
            &PromptAssembleRequest {
                mode: AnchorMode::PlanMode,
                promoted: false,
                restricted: true,
                model_id: Some("deepseek-v3.2".to_owned()),
                sections,
            },
            true,
        );
        let names: Vec<&str> = out.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            vec![ANCHORED_PERSONA_SECTION, "plan:policy", "plan:status"]
        );
        assert_eq!(out[0].interpolate, Some(false));
    }

    #[test]
    fn promoted_turn_restores_all_non_persona_sections() {
        let sections = vec![
            sample_section("harness:identity", -1000.0, "DeepSeek Harness"),
            sample_section("deployment:persona-prefix", 0.0, "Default coding agent"),
            sample_section("tool:pwsh", 1010.0, "PowerShell guidance"),
            sample_section("deployment:persona-suffix", 10200.0, ""),
        ];
        let out = assemble_prompt_sections(
            &PromptAssembleRequest {
                mode: AnchorMode::SpecFix,
                promoted: true,
                restricted: false,
                model_id: Some("deepseek-v3.2".to_owned()),
                sections,
            },
            true,
        );
        let names: Vec<&str> = out.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            vec![ANCHORED_PERSONA_SECTION, "harness:identity", "tool:pwsh"]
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
