# CoreConfig v2 JSON 契约

由 TypeScript 外壳的 `toCoreConfig(config, preservedSectionOrders)` 生成，并在 `new AnchoredRuntime(configJson)` 时由 Rust `CoreConfig::from_json` 严格校验（`deny_unknown_fields`，无 serde 默认值）。

```json
{
  "schemaVersion": 2,
  "promoteOnTurnEnd": true,
  "preserveGuardrailSections": true,
  "suppressOptionalContexts": true,
  "fullPowerAutoDetect": true,
  "maxClassifyBytes": 32768,
  "preservedSectionOrders": [500, 600, 800, 9900]
}
```

| 字段 | 类型 | 约束 | 来源 |
| --- | --- | --- | --- |
| `schemaVersion` | `number` | 必须等于 `2` | 固定常量 |
| `promoteOnTurnEnd` | `boolean` | 必填 | Schemastery `Config.promoteOnTurnEnd` |
| `preserveGuardrailSections` | `boolean` | 必填 | Schemastery `Config.preserveGuardrailSections` |
| `suppressOptionalContexts` | `boolean` | 必填 | Schemastery `Config.clearOptionalContexts` |
| `fullPowerAutoDetect` | `boolean` | 必填 | Schemastery `Config.fullPowerAutoDetect` |
| `maxClassifyBytes` | `number` | 整数，`256..=1048576` | Schemastery `Config.maxClassifyBytes` |
| `preservedSectionOrders` | `number[]` | 有限浮点数数组 | `ctx.systemPrompt.getSectionOrder(...)` |
