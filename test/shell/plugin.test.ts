import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import type { SessionEvent } from '@deepseek-ai/dsh-session'
import { describe, expect, it } from 'vitest'
import { Config, apply, applyWithRuntime } from '../../src/index.js'
import { createMockHost, makeSection } from '../helpers/mock-host.js'

describe('anchored-preset TS shell', () => {
  it('eliminates Turn-2+ deadlock, avoids redundant getAll calls on later turns, and preserves section identity', async () => {
    const host = createMockHost()
    await apply(host.ctx, Config())
    const agent = host.createAgent('session-qa')

    // Blank agent/created must not call tools.getAll at all.
    host.triggerCreated(agent)
    expect(host.getAllCalls()).toBe(0)
    expect(host.activeRestrictions.has('session-qa')).toBe(false)

    host.claimMessage(agent, '你好，今天能做什么？')
    expect(host.getAllCalls()).toBe(2)
    expect(host.activeRestrictions.get('session-qa')).toEqual(['pwsh', 'read', 'web_search', 'web_fetch'])
    expect(host.activeSuppressions.get('session-qa')).toBe(1)

    host.emitSessionEvent(agent.session, { type: 'turn/end' } as unknown as SessionEvent)
    expect(host.activeRestrictions.has('session-qa')).toBe(false)
    expect(host.activeSuppressions.get('session-qa')).toBe(1)

    // Turn 2 message claim must short-circuit without calling tools.getAll again.
    host.claimMessage(agent, '帮我写个脚本')
    expect(host.getAllCalls()).toBe(2)

    const idSection = makeSection('harness:identity', -1000, 'DeepSeek Harness')
    const personaOrig = makeSection('deployment:persona-prefix', 0, 'Default persona')
    const webSection = makeSection('tool:web_search', 2000, 'Web search guidance', {
      replacement: 'updated-notice',
    })

    const assembled = await host.assemblePrompt(agent, {
      sections: [idSection, personaOrig, webSection],
      contexts: [{ name: 'required-cwd', text: 'C:/repo' }],
      variables: {},
    })

    expect(assembled.sections.map((s) => s.name)).toEqual([
      'harness:identity',
      'anchored-persona',
      'tool:web_search',
    ])
    expect(assembled.sections[0]).toBe(idSection)
    expect(assembled.sections[2]).toBe(webSection)
    expect(assembled.contexts).toHaveLength(1)

    host.disposeAgent(agent)
    expect(host.activeSuppressions.has('session-qa')).toBe(false)
    host.disposePlugin()
  })

  it('toggles Plan Mode on and off during Turn 1 without masking candidate tools or losing base_mode', async () => {
    const host = createMockHost({
      planActive: false,
      agentScopedTools: ['agent_local_helper'],
    })
    await apply(host.ctx, Config())
    const agent = host.createAgent('session-plan')

    host.claimMessage(agent, '修复登录接口的 500 报错')
    expect(host.activeRestrictions.get('session-plan')).toEqual(['pwsh', 'read', 'edit'])

    // Entering plan mode mid-Turn-1 lifts the old SpecFix mask first so glob/grep/ask_user_question/exit_plan_mode are discovered.
    host.setPlanActive(true)
    host.emitSessionEvent(agent.session, { type: 'plan/mode' } as unknown as SessionEvent)
    const planAllow = host.activeRestrictions.get('session-plan')
    expect(planAllow).toEqual(['pwsh', 'read', 'glob', 'grep', 'ask_user_question', 'exit_plan_mode'])
    expect(planAllow).not.toContain('agent_local_helper')

    const turn1Prompt = await host.assemblePrompt(agent, {
      sections: [
        makeSection('deployment:persona-prefix', 0, 'Default'),
        makeSection('plan:policy', 500, 'Plan policy'),
        makeSection('ptc:only', 800, 'PTC instructions'),
        makeSection('tool:write', 1200, 'Write tool'),
        makeSection('output:schema', 9900, 'Structured output'),
      ],
      contexts: [],
      variables: {},
    })
    expect(turn1Prompt.sections.map((s) => s.name)).toEqual([
      'anchored-persona',
      'plan:policy',
      'ptc:only',
      'output:schema',
    ])

    // Leaving plan mode (`/plan off`) while still in Turn 1 restores the original SpecFix allowlist!
    host.setPlanActive(false)
    host.emitSessionEvent(agent.session, { type: 'plan/mode' } as unknown as SessionEvent)
    expect(host.activeRestrictions.get('session-plan')).toEqual(['pwsh', 'read', 'edit'])

    host.disposePlugin()
  })

  it('hydrates an already-running session during system-prompt/assemble after HMR reload', async () => {
    const host = createMockHost()
    host.seedProjectionState('session-mid-turn', { mode: 'react', promoted: true })
    await apply(host.ctx, Config())

    const agent = host.createAgent('session-mid-turn')
    const assembled = await host.assemblePrompt(agent, {
      sections: [
        makeSection('deployment:persona-prefix', 0, 'Default persona'),
        makeSection('tool:write', 1200, 'Write guidance'),
      ],
      contexts: [],
      variables: {},
    })
    expect(assembled.sections.map((s) => s.name)).toEqual(['anchored-persona', 'tool:write'])
    expect(assembled.sections[0]?.text).toContain('hands-on software engineer')
    // Promoted hydration skips tools.getAll completely.
    expect(host.getAllCalls()).toBe(0)
    host.disposePlugin()
  })

  it('fails open, rolls back suppression, and leaves prompt untouched when restrict() throws or unscoped root is absent', async () => {
    for (const opts of [{ throwOnRestrict: true }, { throwOnUnscopedGetAll: true }]) {
      const host = createMockHost(opts)
      await apply(host.ctx, Config())
      const agent = host.createAgent('session-fail-open')

      host.claimMessage(agent, '修复登录报错')
      expect(host.activeRestrictions.has('session-fail-open')).toBe(false)
      expect(host.activeSuppressions.has('session-fail-open')).toBe(false)

      const orig = [
        makeSection('deployment:persona-prefix', 0, 'Default'),
        makeSection('tool:edit', 1300, 'Edit tool'),
      ]
      const assembled = await host.assemblePrompt(agent, {
        sections: orig,
        contexts: [],
        variables: {},
      })
      expect(assembled.sections).toBe(orig)
      host.disposePlugin()
    }
  })

  it('never throws inside serial agent/created listener even if runtime throws', async () => {
    const host = createMockHost()
    host.seedProjectionState('session-safe', { mode: 'spec', promoted: false })
    const brokenRuntime = {
      abiVersion: () => 5,
      coreVersion: () => '0.5.0',
      foldableEventTypes: () => ['user/message'],
      liveEventTypes: () => ['user/message'],
      projectionInit: () => ({ mode: null, promoted: false }),
      projectionApply: () => null,
      prepare: () => {
        throw new Error('synthetic prepare boom')
      },
      onSessionEvent: () => ({
        directive: { releaseRestriction: false },
        needsFacts: false,
      }),
      reevaluate: () => ({ releaseRestriction: false }),
      reportRestrictFailed: () => ({ releaseRestriction: false }),
      disposeSession: () => ({ releaseRestriction: false }),
      assemblePrompt: () => null,
      dispose: () => {},
    }

    await applyWithRuntime(host.ctx, Config(), { runtime: brokenRuntime })
    const agent = host.createAgent('session-safe')
    expect(() => host.triggerCreated(agent)).not.toThrow()
    expect(host.warnings.some((w) => w.includes('agent/created failed'))).toBe(true)
    host.disposePlugin()
  })

  it('fails open without crashing when assemblePrompt throws', async () => {
    const host = createMockHost()
    host.seedProjectionState('session-assemble-boom', { mode: 'spec', promoted: true })
    const boomRuntime = {
      abiVersion: () => 5,
      coreVersion: () => '0.5.0',
      foldableEventTypes: () => ['user/message'],
      liveEventTypes: () => ['user/message'],
      projectionInit: () => ({ mode: null, promoted: false }),
      projectionApply: () => null,
      prepare: () => ({ releaseRestriction: false, effectiveMode: 'spec' as const }),
      onSessionEvent: () => ({
        directive: { releaseRestriction: false },
        needsFacts: false,
      }),
      reevaluate: () => ({ releaseRestriction: false }),
      reportRestrictFailed: () => ({ releaseRestriction: false }),
      disposeSession: () => ({ releaseRestriction: false }),
      assemblePrompt: () => {
        throw new Error('synthetic assemble boom')
      },
      dispose: () => {},
    }

    await applyWithRuntime(host.ctx, Config(), { runtime: boomRuntime })
    const agent = host.createAgent('session-assemble-boom')
    const orig = [makeSection('deployment:persona-prefix', 0, 'Default')]
    const assembled = await host.assemblePrompt(agent, {
      sections: orig,
      contexts: [],
      variables: {},
    })
    expect(assembled.sections).toBe(orig)
    expect(host.warnings.some((w) => w.includes('system-prompt/assemble failed'))).toBe(true)
    host.disposePlugin()
  })

  it('short-circuits system-prompt/assemble for skipped agents without calling native assemblePrompt', async () => {
    const host = createMockHost()
    host.seedProjectionState('session-sub', { mode: 'spec', promoted: false })
    let assembleCalls = 0
    const spyRuntime = {
      abiVersion: () => 5,
      coreVersion: () => '0.5.0',
      foldableEventTypes: () => ['user/message'],
      liveEventTypes: () => ['user/message'],
      projectionInit: () => ({ mode: null, promoted: false }),
      projectionApply: () => null,
      prepare: () => ({ releaseRestriction: false, effectiveMode: 'spec' as const }),
      onSessionEvent: () => ({
        directive: { releaseRestriction: false },
        needsFacts: false,
      }),
      reevaluate: () => ({ releaseRestriction: false }),
      reportRestrictFailed: () => ({ releaseRestriction: false }),
      disposeSession: () => ({ releaseRestriction: false }),
      assemblePrompt: () => {
        assembleCalls += 1
        return null
      },
      dispose: () => {},
    }

    await applyWithRuntime(host.ctx, Config(), { runtime: spyRuntime })
    const sub = host.createAgent('session-sub')
    ;(sub.session as { header?: { origin?: string } }).header = { origin: 'subagent' }
    const orig = [makeSection('deployment:persona-prefix', 0, 'Default')]
    const assembled = await host.assemblePrompt(sub, {
      sections: orig,
      contexts: [],
      variables: {},
    })
    expect(assembled.sections).toBe(orig)
    expect(assembleCalls).toBe(0)
    host.disposePlugin()
  })

  it('strictly isolates activation to targetPresets when agentPresets registry is active', async () => {
    const presetsBySession = new Map<string, string | null | undefined>([
      ['s-anchored', 'anchored'],
      ['s-standard', 'standard'],
      ['s-unknown', null],
    ])
    const host = createMockHost()
    ;(host.ctx as unknown as { get: (k: string) => unknown }).get = (key: string) => {
      if (key === 'agentPresets') {
        return {
          composedPreset: () => undefined,
          presetForSession: (s: { id: string }) => presetsBySession.get(s.id) ?? null,
        }
      }
      return undefined
    }

    await apply(host.ctx, Config())

    const anchored = host.createAgent('s-anchored')
    host.claimMessage(anchored, '修复登录报错')
    expect(host.activeRestrictions.get('s-anchored')).toEqual(['pwsh', 'read', 'edit'])

    const standard = host.createAgent('s-standard')
    host.claimMessage(standard, '修复登录报错')
    expect(host.activeRestrictions.has('s-standard')).toBe(false)

    const unknown = host.createAgent('s-unknown')
    host.claimMessage(unknown, '修复登录报错')
    expect(host.activeRestrictions.has('s-unknown')).toBe(false)

    host.disposePlugin()
  })

  it('emits zero-secret debug summary only when debug=true', async () => {
    const debugLines: string[] = []
    const host = createMockHost()
    ;(host.ctx as unknown as { logger: (name: string) => { warn: (m: string) => void; debug: (m: string) => void } }).logger = () => ({
      warn: () => {},
      debug: (m: string) => {
        debugLines.push(m)
      },
    })

    const secretPrompt = '修复 SECRET_TOKEN_12345 报错'
    await apply(host.ctx, { ...Config(), debug: false })
    host.claimMessage(host.createAgent('s-dbg-off'), secretPrompt)
    expect(debugLines).toHaveLength(0)
    host.disposePlugin()

    await apply(host.ctx, { ...Config(), debug: true })
    host.claimMessage(host.createAgent('s-dbg-on'), secretPrompt)
    expect(debugLines).toHaveLength(1)
    expect(debugLines[0]).toContain('mode=spec')
    expect(debugLines[0]).toContain('tools=')
    expect(debugLines[0]).not.toContain('SECRET_TOKEN_12345')
    host.disposePlugin()
  })

  it('activates Full-Power mode via prompt intent or command sync without losing anchored guardrails', async () => {
    const fpSymbol = Symbol.for('dsh.harness.fullPowerSessions')
    delete (globalThis as Record<symbol, unknown>)[fpSymbol]
    const host = createMockHost()
    try {
      await apply(host.ctx, Config())

      // 1. Prompt intent opens Full-Power on Turn 1: full tools unlocked, FULL-POWER persona, shared Map populated
      const fpAgent = host.createAgent('s-fp-intent')
      host.claimMessage(fpAgent, '开启满血模式，不计token彻底重构认证模块')
      expect(host.activeRestrictions.has('s-fp-intent')).toBe(false)
      expect(host.activeSuppressions.has('s-fp-intent')).toBe(false)

      const fpMap = (globalThis as Record<symbol, unknown>)[fpSymbol] as Map<string, { enabled: boolean; source: string; updatedAt: number }> | undefined
      expect(fpMap?.get('s-fp-intent')?.enabled).toBe(true)
      expect(fpMap?.get('s-fp-intent')?.source).toBe('intent')

      const fpPrompt = await host.assemblePrompt(fpAgent, {
        sections: [
          makeSection('deployment:persona-prefix', 0, 'Default'),
          makeSection('tool:pwsh', 1010, 'PowerShell guidance'),
        ],
        contexts: [],
        variables: {},
      })
      expect(fpPrompt.sections.map((s) => s.name)).toEqual(['anchored-persona', 'tool:pwsh'])
      expect(fpPrompt.sections[0]?.text).toContain('FULL-POWER MODE')
      expect(fpPrompt.sections[0]?.text).toContain('Subagent model & prompt contract')

      // 2. Normal Turn-1 session can be toggled to Full-Power mid-session via shared command Map
      const cmdAgent = host.createAgent('s-fp-cmd')
      host.claimMessage(cmdAgent, '修复报错')
      expect(host.activeRestrictions.get('s-fp-cmd')).toEqual(['pwsh', 'read', 'edit'])
      fpMap?.set('s-fp-cmd', { enabled: true, source: 'command', updatedAt: Date.now() })

      const cmdPrompt = await host.assemblePrompt(cmdAgent, {
        sections: [
          makeSection('deployment:persona-prefix', 0, 'Default'),
          makeSection('tool:pwsh', 1010, 'PowerShell guidance'),
        ],
        contexts: [],
        variables: {},
      })
      expect(host.activeRestrictions.has('s-fp-cmd')).toBe(false)
      expect(cmdPrompt.sections[0]?.text).toContain('FULL-POWER MODE')

      host.disposeAgent(fpAgent)
      expect(fpMap?.has('s-fp-intent')).toBe(false)
      host.disposePlugin()
    } finally {
      delete (globalThis as Record<symbol, unknown>)[fpSymbol]
    }
  })

  it('command(true) -> config(false) fallback exits FULL-POWER MODE, restores standard persona, and re-suppresses runtime contexts', async () => {
    const fpSymbol = Symbol.for('dsh.harness.fullPowerSessions')
    delete (globalThis as Record<symbol, unknown>)[fpSymbol]
    const host = createMockHost()
    try {
      await apply(host.ctx, Config())
      const agent = host.createAgent('s-fp-config-fallback')
      host.claimMessage(agent, '修复登录接口的 500 报错')
      expect(host.activeRestrictions.get('s-fp-config-fallback')).toEqual(['pwsh', 'read', 'edit'])
      expect(host.activeSuppressions.get('s-fp-config-fallback')).toBe(1)

      // TurnEnd promotes the Turn-1 session: restriction lifted, suppression stays active.
      host.emitSessionEvent(agent.session, { type: 'turn/end' } as unknown as SessionEvent)
      expect(host.activeRestrictions.has('s-fp-config-fallback')).toBe(false)
      expect(host.activeSuppressions.get('s-fp-config-fallback')).toBe(1)

      const fpMap = (globalThis as Record<symbol, unknown>)[fpSymbol] as Map<
        string,
        { enabled: boolean; source: string; updatedAt: number }
      >
      fpMap.set('s-fp-config-fallback', { enabled: true, source: 'command', updatedAt: Date.now() })
      const fullPowerPrompt = await host.assemblePrompt(agent, {
        sections: [
          makeSection('deployment:persona-prefix', 0, 'Default'),
          makeSection('tool:pwsh', 1010, 'PowerShell guidance'),
        ],
        contexts: [],
        variables: {},
      })
      expect(fullPowerPrompt.sections[0]?.text).toContain('FULL-POWER MODE')
      expect(host.activeSuppressions.has('s-fp-config-fallback')).toBe(false)

      // Token governor's config fallback explicitly disables Full-Power: the very next
      // assembly must leave FULL-POWER MODE, restore the base AnchorMode persona, and
      // re-suppress optional runtime contexts.
      fpMap.set('s-fp-config-fallback', { enabled: false, source: 'config', updatedAt: Date.now() })
      const restoredPrompt = await host.assemblePrompt(agent, {
        sections: [
          makeSection('deployment:persona-prefix', 0, 'Default'),
          makeSection('tool:pwsh', 1010, 'PowerShell guidance'),
        ],
        contexts: [],
        variables: {},
      })
      expect(restoredPrompt.sections[0]?.name).toBe('anchored-persona')
      expect(restoredPrompt.sections[0]?.text).not.toContain('FULL-POWER MODE')
      expect(restoredPrompt.sections[0]?.text).toContain('helpful software engineer assistant')
      expect(host.activeSuppressions.get('s-fp-config-fallback')).toBe(1)
      host.disposePlugin()
    } finally {
      delete (globalThis as Record<symbol, unknown>)[fpSymbol]
    }
  })

  it('command(true) -> shared entry delete fallback exits FULL-POWER MODE, restores standard persona, and re-suppresses runtime contexts', async () => {
    const fpSymbol = Symbol.for('dsh.harness.fullPowerSessions')
    delete (globalThis as Record<symbol, unknown>)[fpSymbol]
    const host = createMockHost()
    try {
      await apply(host.ctx, Config())
      const agent = host.createAgent('s-fp-delete-fallback')
      host.claimMessage(agent, '修复登录接口的 500 报错')
      host.emitSessionEvent(agent.session, { type: 'turn/end' } as unknown as SessionEvent)
      expect(host.activeRestrictions.has('s-fp-delete-fallback')).toBe(false)
      expect(host.activeSuppressions.get('s-fp-delete-fallback')).toBe(1)

      const fpMap = (globalThis as Record<symbol, unknown>)[fpSymbol] as Map<
        string,
        { enabled: boolean; source: string; updatedAt: number }
      >
      fpMap.set('s-fp-delete-fallback', { enabled: true, source: 'command', updatedAt: Date.now() })
      const fullPowerPrompt = await host.assemblePrompt(agent, {
        sections: [
          makeSection('deployment:persona-prefix', 0, 'Default'),
          makeSection('tool:pwsh', 1010, 'PowerShell guidance'),
        ],
        contexts: [],
        variables: {},
      })
      expect(fullPowerPrompt.sections[0]?.text).toContain('FULL-POWER MODE')
      expect(host.activeSuppressions.has('s-fp-delete-fallback')).toBe(false)

      // Legacy `/token-guard turbo auto` deletes the shared entry rather than writing
      // `{ enabled: false, source: 'config' }`.
      fpMap.delete('s-fp-delete-fallback')
      const restoredPrompt = await host.assemblePrompt(agent, {
        sections: [
          makeSection('deployment:persona-prefix', 0, 'Default'),
          makeSection('tool:pwsh', 1010, 'PowerShell guidance'),
        ],
        contexts: [],
        variables: {},
      })
      expect(restoredPrompt.sections[0]?.name).toBe('anchored-persona')
      expect(restoredPrompt.sections[0]?.text).not.toContain('FULL-POWER MODE')
      expect(restoredPrompt.sections[0]?.text).toContain('helpful software engineer assistant')
      expect(host.activeSuppressions.get('s-fp-delete-fallback')).toBe(1)

      // Subsequent assemblies stay in standard mode without stacking extra suppressions.
      const stablePrompt = await host.assemblePrompt(agent, {
        sections: [makeSection('deployment:persona-prefix', 0, 'Default')],
        contexts: [],
        variables: {},
      })
      expect(stablePrompt.sections[0]?.text).not.toContain('FULL-POWER MODE')
      expect(host.activeSuppressions.get('s-fp-delete-fallback')).toBe(1)
      host.disposePlugin()
    } finally {
      delete (globalThis as Record<symbol, unknown>)[fpSymbol]
    }
  })

  it('applies and tracks an initial command/config Full-Power entry at prepare time so a later delete still exits FULL-POWER MODE', async () => {
    const fpSymbol = Symbol.for('dsh.harness.fullPowerSessions')
    delete (globalThis as Record<symbol, unknown>)[fpSymbol]
    const fpMap = new Map<string, { enabled: boolean; source: string; updatedAt: number }>()
    ;(globalThis as Record<symbol, unknown>)[fpSymbol] = fpMap
    const host = createMockHost()
    try {
      fpMap.set('s-fp-prepared', { enabled: true, source: 'config', updatedAt: Date.now() })
      await apply(host.ctx, Config())

      const agent = host.createAgent('s-fp-prepared')
      host.claimMessage(agent, '修复登录接口的 500 报错')
      // An external command/config entry present during prepare overrides Turn-1 anchoring.
      expect(host.activeRestrictions.has('s-fp-prepared')).toBe(false)
      expect(host.activeSuppressions.has('s-fp-prepared')).toBe(false)

      host.emitSessionEvent(agent.session, { type: 'turn/end' } as unknown as SessionEvent)
      const fullPowerPrompt = await host.assemblePrompt(agent, {
        sections: [
          makeSection('deployment:persona-prefix', 0, 'Default'),
          makeSection('tool:pwsh', 1010, 'PowerShell guidance'),
        ],
        contexts: [],
        variables: {},
      })
      expect(fullPowerPrompt.sections[0]?.text).toContain('FULL-POWER MODE')

      fpMap.delete('s-fp-prepared')
      const restoredPrompt = await host.assemblePrompt(agent, {
        sections: [
          makeSection('deployment:persona-prefix', 0, 'Default'),
          makeSection('tool:pwsh', 1010, 'PowerShell guidance'),
        ],
        contexts: [],
        variables: {},
      })
      expect(restoredPrompt.sections[0]?.text).not.toContain('FULL-POWER MODE')
      expect(restoredPrompt.sections[0]?.text).toContain('helpful software engineer assistant')
      expect(host.activeSuppressions.get('s-fp-prepared')).toBe(1)
      host.disposePlugin()
    } finally {
      delete (globalThis as Record<symbol, unknown>)[fpSymbol]
    }
  })

  it('releases Turn-1 restriction and suppression on session/disposed alone without agent/disposed and tolerates unknown sessions', async () => {
    const host = createMockHost()
    await apply(host.ctx, Config())

    const agent = host.createAgent('s-disposed-handles')
    host.claimMessage(agent, '修复登录接口的 500 报错')
    expect(host.activeRestrictions.get('s-disposed-handles')).toEqual(['pwsh', 'read', 'edit'])
    expect(host.activeSuppressions.get('s-disposed-handles')).toBe(1)

    // Only `session/disposed` fires; `host.disposeAgent` (agent/disposed) is never called.
    host.disposeSession(agent.session)
    expect(host.activeRestrictions.has('s-disposed-handles')).toBe(false)
    expect(host.activeSuppressions.has('s-disposed-handles')).toBe(false)
    // A later agent/disposed for the same already-cleaned session stays idempotent.
    expect(() => host.disposeAgent(agent)).not.toThrow()

    // A session with no handles entry (never prepared) must be a safe disposal no-op.
    const neverPrepared = host.createAgent('s-disposed-no-handles')
    expect(() => host.disposeSession(neverPrepared.session)).not.toThrow()
    expect(() => host.disposeSession(neverPrepared.session)).not.toThrow()
    expect(host.activeRestrictions.size).toBe(0)
    expect(host.activeSuppressions.size).toBe(0)
    expect(host.warnings.filter((warning) => warning.includes('session/disposed'))).toEqual([])
    host.disposePlugin()
  })

  it('clears external Full-Power apply state on session/disposed so a later intent session is not forced back to standard mode', async () => {
    const fpSymbol = Symbol.for('dsh.harness.fullPowerSessions')
    delete (globalThis as Record<symbol, unknown>)[fpSymbol]
    const fpMap = new Map<string, { enabled: boolean; source: string; updatedAt: number }>()
    ;(globalThis as Record<symbol, unknown>)[fpSymbol] = fpMap
    const host = createMockHost()
    try {
      await apply(host.ctx, Config())
      // 1) External command applies Full-Power and records the session in the shell's external set.
      const first = host.createAgent('s-fp-disposed')
      host.claimMessage(first, '修复登录接口的 500 报错')
      host.emitSessionEvent(first.session, { type: 'turn/end' } as unknown as SessionEvent)
      fpMap.set('s-fp-disposed', { enabled: true, source: 'command', updatedAt: Date.now() })
      const fullPowerPrompt = await host.assemblePrompt(first, {
        sections: [makeSection('deployment:persona-prefix', 0, 'Default')],
        contexts: [],
        variables: {},
      })
      expect(fullPowerPrompt.sections[0]?.text).toContain('FULL-POWER MODE')

      // 2) Remove the shared entry and dispose via session/disposed only (no agent/disposed).
      fpMap.delete('s-fp-disposed')
      host.disposeSession(first.session)
      expect(host.activeRestrictions.has('s-fp-disposed')).toBe(false)
      expect(host.activeSuppressions.has('s-fp-disposed')).toBe(false)

      // 3) Reuse the same session id with a prompt-driven Full-Power intent. If cleanup left
      //    a stale externalFullPowerApplied entry, assembling with no shared entry would
      //    call setFullPower(false) and wrongly drop back to the standard persona.
      const second = host.createAgent('s-fp-disposed')
      host.claimMessage(second, '开启满血模式，不计token彻底重构认证模块')
      expect(fpMap.get('s-fp-disposed')?.enabled).toBe(true)
      expect(fpMap.get('s-fp-disposed')?.source).toBe('intent')
      fpMap.delete('s-fp-disposed')

      const reusedPrompt = await host.assemblePrompt(second, {
        sections: [makeSection('deployment:persona-prefix', 0, 'Default')],
        contexts: [],
        variables: {},
      })
      expect(reusedPrompt.sections[0]?.text).toContain('FULL-POWER MODE')
      host.disposePlugin()
    } finally {
      delete (globalThis as Record<symbol, unknown>)[fpSymbol]
    }
  })

  it('filters missing/undefined section orders cleanly for DSH 0.4.x compatibility', async () => {
    const host = createMockHost()
    const origGetSectionOrder = host.ctx.systemPrompt.getSectionOrder.bind(host.ctx.systemPrompt)
    host.ctx.systemPrompt.getSectionOrder = ((name: Parameters<typeof origGetSectionOrder>[0]) =>
      name === 'STRUCTURED_OUTPUT' ? undefined : origGetSectionOrder(name)) as typeof host.ctx.systemPrompt.getSectionOrder
    await apply(host.ctx, Config())
    const agent = host.createAgent('s-dsh-04')
    host.claimMessage(agent, '修复登录接口的 500 报错')
    expect(host.activeRestrictions.get('s-dsh-04')).toEqual(['pwsh', 'read', 'edit'])
    host.disposeAgent(agent)
    host.disposePlugin()
  })

  it('excludes removed DSH 0.4 workflow-ptc / tool-workflow packages from cordis.patch.yml while keeping subagent tools', () => {
    const patchPath = fileURLToPath(new URL('../../cordis.patch.yml', import.meta.url))
    const patchYaml = readFileSync(patchPath, 'utf8')
    expect(patchYaml).not.toContain('@deepseek-ai/dsh-workflow-ptc')
    expect(patchYaml).not.toContain('@deepseek-ai/dsh-tool-workflow')
    expect(patchYaml).not.toContain('workflowEngine')
    expect(patchYaml).toContain("id: tool-subagent-control")
    expect(patchYaml).toContain("id: tool-subagent")
    expect(patchYaml).toContain("id: tool-subagent-fork")
  })

  it('evaluates cordis.patch.yml progress-updates and customSkillDirs !!js expressions cleanly across DSH 0.4.x and 0.3.x', async () => {
    const { mkdtempSync, mkdirSync, rmSync, writeFileSync } = await import('node:fs')
    const { tmpdir } = await import('node:os')
    const { join } = await import('node:path')
    const { pathToFileURL } = await import('node:url')

    const patchPath = fileURLToPath(new URL('../../cordis.patch.yml', import.meta.url))
    const patchYaml = readFileSync(patchPath, 'utf8')
    const progressMatch = /id:\s*progress-updates[\s\S]*?disabled:\s*!!js\s+"([^"]+)"/.exec(patchYaml)
    const skillsMatch = /customSkillDirs:\s*!!js\s+"([^"]+)"/.exec(patchYaml)
    expect(progressMatch?.[1]).toBeTruthy()
    expect(skillsMatch?.[1]).toBeTruthy()

    const evalCordisExpr = new Function('ctx', 'expr', 'with (ctx) { return eval(expr) }') as (
      c: Record<string, unknown>,
      e: string,
    ) => unknown

    const tmp04 = mkdtempSync(join(tmpdir(), 'dsh-ap-04-'))
    const tmp03 = mkdtempSync(join(tmpdir(), 'dsh-ap-03-'))
    const origArgv1 = process.argv[1]
    try {
      const puDir = join(tmp04, 'node_modules', '@deepseek-ai', 'dsh-progress-updates')
      const apDir = join(tmp04, 'node_modules', '@deepseek-ai', 'dsh-agent-preset')
      const skillsDir = join(apDir, 'skills')
      mkdirSync(puDir, { recursive: true })
      mkdirSync(join(skillsDir, 'dsh-doc'), { recursive: true })
      writeFileSync(join(puDir, 'package.json'), '{"name":"@deepseek-ai/dsh-progress-updates","version":"0.4.0-rc.1"}')
      writeFileSync(join(apDir, 'package.json'), '{"name":"@deepseek-ai/dsh-agent-preset","version":"0.4.0-rc.1"}')

      // Profile plugin baseUrl lives in tmp03 (without built-in packages), while host loader baseUrl lives in tmp04.
      process.argv[1] = join(tmp03, 'entry.js')
      const ctx04: Record<string, unknown> = {
        baseUrl: pathToFileURL(join(tmp03, 'cordis.patch.yml')).href,
        get: (k: string) => (k === 'loader' ? { ctx: { baseUrl: pathToFileURL(join(tmp04, 'cordis.yml')).href } } : undefined),
      }
      ctx04.ctx = ctx04
      expect(evalCordisExpr(ctx04, progressMatch![1]!)).toBe(false)
      expect(evalCordisExpr(ctx04, skillsMatch![1]!)).toEqual([skillsDir])

      // DSH 0.3.x simulation: neither dsh-progress-updates nor dsh-agent-preset/skills exists.
      const ctx03: Record<string, unknown> = {
        baseUrl: pathToFileURL(join(tmp03, 'cordis.patch.yml')).href,
        get: () => undefined,
      }
      ctx03.ctx = ctx03
      expect(evalCordisExpr(ctx03, progressMatch![1]!)).toBe(true)
      expect(evalCordisExpr(ctx03, skillsMatch![1]!)).toEqual([])
    } finally {
      if (origArgv1 !== undefined) process.argv[1] = origArgv1
      rmSync(tmp04, { recursive: true, force: true })
      rmSync(tmp03, { recursive: true, force: true })
    }
  })
})
