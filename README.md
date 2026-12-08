# @harnessagent/anchored-preset

Rust + N-API multi-signal task-anchoring and deadlock-free bootstrap plugin for DeepSeek Harness (`anchored-standard`).

## Highlights

- **Multi-signal first-turn classifier (`crates/anchored-core`)**: classifies the first real user prompt into 8 capability-aware anchors (`spec`, `react`, `plan`, `web_research`, `office_doc`, `orchestration`, `interactive_ops`, `weak`) with ASCII word-boundary safety and multi-byte UTF-8 boundary protection.
- **Deadlock-free session FSM**: promotes to the full preset catalog monotonically on the first durable `tool/call`, `tool/ptc-dispatch-start`, **or** `turn/end` (eliminating the Turn-2+ tool starvation deadlock after conversational Turn-1 openings).
- **Guardrail-preserving prompt & catalog projection**: retains `plan:policy`, `plan:status`, `team:policy`, `exit_plan_mode`, `ask_user_question`, and `team_task_*` even during Turn-1 anchoring, and fails open whenever mandatory tools are absent.
- **Zero-drift composition**: attaches as a single row (`anchored-tool-bootstrap`) inside a preset derived dynamically from the host's live `standard` preset rather than maintaining a frozen copy of `standard.patch.yml`.
