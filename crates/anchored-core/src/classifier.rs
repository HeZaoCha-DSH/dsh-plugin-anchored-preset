//! Deterministic multi-signal first-turn user intent classifier.
//!
//! Extends the original 3-way (`spec` / `react` / `weak`) reasoning anchor with
//! explicit capability anchors for modern DeepSeek Harness surfaces (`plan`,
//! `web_research`, `office_doc`, `orchestration`, `interactive_ops`) so first-turn
//! tool restrictions never starve non-coding or multi-agent requests.

use serde::{Deserialize, Serialize};

/// Canonical task anchor modes persisted in session projection state.
///
/// The first three serialize to `"weak"`, `"spec"`, and `"react"` so existing
/// persisted session projections upgrade seamlessly without migration loss.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AnchorMode {
    #[serde(rename = "weak")]
    GeneralWeak,
    #[serde(rename = "spec")]
    SpecFix,
    #[serde(rename = "react")]
    ReactBuild,
    #[serde(rename = "plan")]
    PlanMode,
    #[serde(rename = "web_research")]
    WebResearch,
    #[serde(rename = "office_doc")]
    OfficeDoc,
    #[serde(rename = "orchestration")]
    Orchestration,
    #[serde(rename = "interactive_ops")]
    InteractiveOps,
}

impl AnchorMode {
    /// Stable wire string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GeneralWeak => "weak",
            Self::SpecFix => "spec",
            Self::ReactBuild => "react",
            Self::PlanMode => "plan",
            Self::WebResearch => "web_research",
            Self::OfficeDoc => "office_doc",
            Self::Orchestration => "orchestration",
            Self::InteractiveOps => "interactive_ops",
        }
    }

    /// Parse a wire string representation into [`AnchorMode`].
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "weak" => Some(Self::GeneralWeak),
            "spec" => Some(Self::SpecFix),
            "react" => Some(Self::ReactBuild),
            "plan" => Some(Self::PlanMode),
            "web_research" => Some(Self::WebResearch),
            "office_doc" => Some(Self::OfficeDoc),
            "orchestration" => Some(Self::Orchestration),
            "interactive_ops" => Some(Self::InteractiveOps),
            _ => None,
        }
    }
}

/// Diagnostic breakdown returned by [`classify_detailed`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassificationReport {
    pub mode: AnchorMode,
    pub spec_score: u32,
    pub react_score: u32,
    pub plan_score: u32,
    pub web_score: u32,
    pub office_score: u32,
    pub orchestration_score: u32,
    pub interactive_score: u32,
}

const REACT_CUES: &[(&str, u32)] = &[
    ("开发", 2),
    ("创建", 2),
    ("写一个", 3),
    ("写个", 3),
    ("生成", 2),
    ("从零", 3),
    ("做一个", 3),
    ("做个", 3),
    ("搞一个", 3),
    ("游戏", 2),
    ("网页", 2),
    ("网站", 2),
    ("构建", 2),
    ("新项目", 3),
    ("搭建", 2),
    ("实现", 2),
    ("做出", 2),
    ("上线", 2),
    ("落地", 2),
    ("脚本", 2),
    ("应用", 2),
    ("添加", 2),
    ("新增", 2),
    ("build", 2),
    ("create", 2),
    ("develop", 2),
    ("generate", 2),
    ("implement", 2),
    ("make a", 3),
    ("new project", 3),
    ("scaffold", 3),
];

const SPEC_CUES: &[(&str, u32)] = &[
    ("修复", 3),
    ("修一下", 3),
    ("修改", 2),
    ("改一下", 2),
    ("调整", 2),
    ("完善", 2),
    ("润色", 2),
    ("排版", 2),
    ("措辞", 2),
    ("替换", 2),
    ("删除", 2),
    ("删掉", 2),
    ("移除", 2),
    ("去掉", 2),
    ("清理", 2),
    ("整理", 2),
    ("调试", 3),
    ("重构", 3),
    ("维护", 2),
    ("排查", 3),
    ("报错", 3),
    ("出错", 3),
    ("崩溃", 3),
    ("优化", 2),
    ("审查", 3),
    ("异常", 3),
    ("故障", 3),
    ("迁移", 2),
    ("升级", 2),
    ("兼容", 2),
    ("为什么", 2),
    ("review", 3),
    ("fix", 3),
    ("debug", 3),
    ("refactor", 3),
    ("maintain", 2),
    ("repair", 3),
    ("broken", 3),
    ("traceback", 3),
    ("exception", 3),
    ("panic", 3),
    ("edit", 2),
    ("modify", 2),
    ("tweak", 2),
    ("adjust", 2),
    ("update", 2),
    ("polish", 2),
    ("rename", 2),
    ("delete", 2),
    ("remove", 2),
    ("cleanup", 2),
];

const PLAN_CUES: &[(&str, u32)] = &[
    ("设计方案", 4),
    ("实施方案", 4),
    ("只出方案", 5),
    ("不要改代码", 5),
    ("先规划", 4),
    ("先出计划", 4),
    ("架构方案", 4),
    ("技术方案", 3),
    ("/plan", 5),
    ("plan mode", 5),
    ("implementation plan", 4),
    ("design a plan", 4),
    ("do not edit files", 4),
    ("plan only", 5),
    ("exit_plan_mode", 5),
];

const WEB_CUES: &[(&str, u32)] = &[
    ("联网搜索", 5),
    ("上网查", 5),
    ("搜索网页", 5),
    ("查一下最新", 4),
    ("最新文档", 4),
    ("最新资讯", 4),
    ("最新价格", 4),
    ("抓取网页", 5),
    ("访问链接", 4),
    ("打开网址", 4),
    ("web_search", 5),
    ("web_fetch", 5),
    ("search the web", 5),
    ("search online", 5),
    ("fetch url", 5),
    ("latest release", 4),
    ("latest news", 4),
    ("https://", 3),
    ("http://", 3),
];

const OFFICE_CUES: &[(&str, u32)] = &[
    (".docx", 5),
    (".pptx", 5),
    (".xlsx", 5),
    ("word文档", 5),
    ("word 文档", 5),
    ("ppt幻灯片", 5),
    ("幻灯片", 4),
    ("演示文稿", 5),
    ("excel表格", 5),
    ("excel 表格", 5),
    ("电子表格", 4),
    ("生成pdf", 4),
    ("导出pdf", 4),
    ("office_render", 5),
    ("office_convert", 5),
    ("office_recalc", 5),
    ("powerpoint", 5),
    ("spreadsheet", 4),
    ("slide deck", 5),
];

const ORCHESTRATION_CUES: &[(&str, u32)] = &[
    ("子智能体", 5),
    ("多智能体", 5),
    ("并行委派", 5),
    ("委派给", 4),
    ("团队模式", 5),
    ("agent team", 5),
    ("subagent", 5),
    ("subagent_fork", 5),
    ("list_subagent_models", 5),
    ("ralph", 5),
    ("workflow", 4),
    ("编排工作流", 5),
];

const INTERACTIVE_CUES: &[(&str, u32)] = &[
    ("交互式终端", 5),
    ("打开终端", 4),
    ("持续终端", 4),
    ("操作桌面", 5),
    ("点击屏幕", 5),
    ("电脑操作", 5),
    ("截图并点击", 5),
    ("git worktree", 4),
    ("创建worktree", 5),
    ("创建 worktree", 5),
    ("computer_use", 5),
    ("computer use", 5),
    ("terminal_create", 5),
    ("worktree_create", 5),
];

/// Truncate a UTF-8 slice at or below `max_bytes` without splitting a codepoint.
pub fn truncate_utf8_prefix(input: &str, max_bytes: usize) -> &str {
    if input.len() <= max_bytes {
        return input;
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    &input[..end]
}

fn is_ascii_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Count non-overlapping matches of `needle` in lowercased `haystack`.
///
/// Pure ASCII alphabetic needles enforce word boundaries so `"fix"` matches
/// `"fix bug"` and `"fix:"` without false-matching `"prefix"` or `"fixture"`.
/// CJK, punctuation, URL-scheme (`https://`), and extension (`.docx`) needles
/// match as substrings.
fn count_cue_hits(haystack_lower: &str, needle: &str) -> u32 {
    if needle.is_empty() || haystack_lower.len() < needle.len() {
        return 0;
    }
    let enforce_word_boundary = needle
        .bytes()
        .all(|b| b.is_ascii_alphabetic() || b == b' ' || b == b'_');
    let bytes = haystack_lower.as_bytes();
    let mut count = 0_u32;
    let mut offset = 0_usize;
    while let Some(pos) = haystack_lower[offset..].find(needle) {
        let start = offset + pos;
        let end = start + needle.len();
        let boundary_ok = if enforce_word_boundary {
            let left_ok = start == 0 || !is_ascii_word_byte(bytes[start - 1]);
            let right_ok = end == bytes.len() || !is_ascii_word_byte(bytes[end]);
            left_ok && right_ok
        } else {
            true
        };
        if boundary_ok {
            count = count.saturating_add(1);
        }
        offset = end;
    }
    count
}

fn score_table(haystack_lower: &str, table: &[(&str, u32)]) -> u32 {
    let mut total = 0_u32;
    for &(cue, weight) in table {
        let hits = count_cue_hits(haystack_lower, cue);
        if hits > 0 {
            total = total.saturating_add(hits.saturating_mul(weight));
        }
    }
    total
}

/// Classify a user prompt with detailed per-intent scores.
pub fn classify_detailed(text: &str, max_bytes: usize) -> ClassificationReport {
    let bounded = truncate_utf8_prefix(text.trim(), max_bytes);
    if bounded.is_empty() {
        return ClassificationReport {
            mode: AnchorMode::GeneralWeak,
            spec_score: 0,
            react_score: 0,
            plan_score: 0,
            web_score: 0,
            office_score: 0,
            orchestration_score: 0,
            interactive_score: 0,
        };
    }

    let lower = bounded.to_lowercase();
    let spec_score = score_table(&lower, SPEC_CUES);
    let react_score = score_table(&lower, REACT_CUES);
    let plan_score = score_table(&lower, PLAN_CUES);
    let web_score = score_table(&lower, WEB_CUES);
    let office_score = score_table(&lower, OFFICE_CUES);
    let orchestration_score = score_table(&lower, ORCHESTRATION_CUES);
    let interactive_score = score_table(&lower, INTERACTIVE_CUES);

    // Specialized capability anchors require a clear threshold (>= 4) and must
    // strictly beat competing capability and coding anchors so ordinary coding
    // prompts mentioning "http://" in a stack trace stay in `SpecFix`.
    let specialized = [
        (AnchorMode::PlanMode, plan_score),
        (AnchorMode::OfficeDoc, office_score),
        (AnchorMode::Orchestration, orchestration_score),
        (AnchorMode::InteractiveOps, interactive_score),
        (AnchorMode::WebResearch, web_score),
    ];

    let mut top_special = (AnchorMode::GeneralWeak, 0_u32);
    for (candidate_mode, score) in specialized {
        if score > top_special.1 {
            top_special = (candidate_mode, score);
        }
    }

    let coding_max = spec_score.max(react_score);
    let mode = if top_special.1 >= 4 && top_special.1 >= coding_max {
        top_special.0
    } else if react_score > spec_score {
        AnchorMode::ReactBuild
    } else if spec_score > react_score {
        AnchorMode::SpecFix
    } else {
        AnchorMode::GeneralWeak
    };

    ClassificationReport {
        mode,
        spec_score,
        react_score,
        plan_score,
        web_score,
        office_score,
        orchestration_score,
        interactive_score,
    }
}

/// Convenience classifier returning the winning [`AnchorMode`].
pub fn classify_task(text: &str, max_bytes: usize) -> AnchorMode {
    classify_detailed(text, max_bytes).mode
}

#[cfg(test)]
mod tests {
    use super::{AnchorMode, classify_task, truncate_utf8_prefix};
    use crate::config::DEFAULT_MAX_CLASSIFY_BYTES;

    #[test]
    fn classifies_core_coding_and_conversational_anchors() {
        assert_eq!(
            classify_task(
                "帮我修复登录接口的 500 报错和异常堆栈",
                DEFAULT_MAX_CLASSIFY_BYTES
            ),
            AnchorMode::SpecFix
        );
        assert_eq!(
            classify_task("从零开发一个贪吃蛇网页小游戏", DEFAULT_MAX_CLASSIFY_BYTES),
            AnchorMode::ReactBuild
        );
        assert_eq!(
            classify_task("你好，请问你能做什么？", DEFAULT_MAX_CLASSIFY_BYTES),
            AnchorMode::GeneralWeak
        );
    }

    #[test]
    fn enforces_ascii_word_boundaries_against_substring_false_positives() {
        // "prefix" and "fixture" must NOT trigger `fix` (`SpecFix`).
        assert_eq!(
            classify_task(
                "What does the prefix notation mean?",
                DEFAULT_MAX_CLASSIFY_BYTES
            ),
            AnchorMode::GeneralWeak
        );
    }

    #[test]
    fn classifies_specialized_capability_anchors() {
        assert_eq!(
            classify_task(
                "先出设计方案和实施方案，不要改代码",
                DEFAULT_MAX_CLASSIFY_BYTES
            ),
            AnchorMode::PlanMode
        );
        assert_eq!(
            classify_task(
                "帮我联网搜索 Rust 1.98 最新文档并访问 https://doc.rust-lang.org",
                DEFAULT_MAX_CLASSIFY_BYTES
            ),
            AnchorMode::WebResearch
        );
        assert_eq!(
            classify_task(
                "把季度财报整理并制作成汇报用的 .pptx 演示文稿",
                DEFAULT_MAX_CLASSIFY_BYTES
            ),
            AnchorMode::OfficeDoc
        );
        assert_eq!(
            classify_task(
                "开启子智能体并行委派审查前端和后端模块",
                DEFAULT_MAX_CLASSIFY_BYTES
            ),
            AnchorMode::Orchestration
        );
        assert_eq!(
            classify_task(
                "打开交互式终端并创建 git worktree 跑集成验证",
                DEFAULT_MAX_CLASSIFY_BYTES
            ),
            AnchorMode::InteractiveOps
        );
    }

    #[test]
    fn stack_trace_with_single_http_url_stays_spec_fix() {
        let prompt =
            "排查修复报错 panic: connection refused at http://127.0.0.1:8080/api debug traceback";
        assert_eq!(
            classify_task(prompt, DEFAULT_MAX_CLASSIFY_BYTES),
            AnchorMode::SpecFix
        );
    }

    #[test]
    fn utf8_truncation_never_panics_on_multibyte_boundaries() {
        let mut rng = fastrand::Rng::with_seed(0xA4C0_2026);
        let alphabet = ['a', 'Z', '0', '/', '修', '复', '🚀', 'é', '—', '\n', ' '];
        for _ in 0..1000 {
            let char_len = rng.usize(0..120);
            let text: String = (0..char_len)
                .map(|_| alphabet[rng.usize(0..alphabet.len())])
                .collect();
            let limit = rng.usize(0..512);
            let prefix = truncate_utf8_prefix(&text, limit);
            assert!(prefix.len() <= limit);
            assert!(text.starts_with(prefix));
            let _ = classify_task(&text, limit.max(1));
        }
    }
}
