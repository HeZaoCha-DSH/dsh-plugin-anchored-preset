import type { SessionEvent } from '@deepseek-ai/dsh-session'
import { describe, expect, it } from 'vitest'
import { Config, apply, applyWithRuntime } from '../../src/index.js'
import { createMockHost, makeSection } from '../helpers/mock-host.js'

describe('anchored-preset TS shell', () => {
  it('eliminates Turn-2+ deadlock when Turn 1 ends without tool calls and preserves section identity', async () => {
    const host = createMockHost()
    await apply(host.ctx, Config())
    const agent = host.createAgent('session-qa')

    host.triggerCreated(agent)
    expect(host.activeRestrictions.has('session-qa')).toBe(false)

    host.claimMessage(agent, '你好，今天能做什么？')
    expect(host.activeRestrictions.get('session-qa')).toEqual(['pwsh', 'read'])
    expect(host.activeSuppressions.get('session-qa')).toBe(1)

    host.emitSessionEvent(agent.session, { type: 'turn/end' } as unknown as SessionEvent)
    expect(host.activeRestrictions.has('session-qa')).toBe(false)
    expect(host.activeSuppressions.get('session-qa')).toBe(1)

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
      'anchored-persona',
      'harness:identity',
      'tool:web_search',
    ])
    // Native PromptPlan returns indices so original section objects (and replacement/order) are preserved verbatim.
    expect(assembled.sections[1]).toBe(idSection)
    expect(assembled.sections[2]).toBe(webSection)
    expect(assembled.contexts).toHaveLength(1)

    host.disposeAgent(agent)
    expect(host.activeSuppressions.has('session-qa')).toBe(false)
    host.disposePlugin()
  })

  it('ignores exit_plan_mode when planActive is false and omits agent-scoped tools from restrict({allow})', async () => {
    const host = createMockHost({
      planActive: false,
      agentScopedTools: ['exit_plan_mode'],
    })
    await apply(host.ctx, Config())
    const agent = host.createAgent('session-plan')

    // Even with exit_plan_mode visible on the agent, planActive=false keeps ReactBuild.
    host.claimMessage(agent, '从零开发一个新的贪吃蛇网页小游戏')
    expect(host.activeRestrictions.get('session-plan')).toEqual(['pwsh', 'read', 'write'])

    // Plan mode turns on dynamically before Turn 1 finishes -> reevaluates without throwing on agent-scoped exit_plan_mode.
    host.setPlanActive(true)
    host.emitSessionEvent(agent.session, { type: 'plan/mode' } as unknown as SessionEvent)
    const allow = host.activeRestrictions.get('session-plan')
    expect(allow).toEqual(['pwsh', 'read', 'glob', 'grep', 'ask_user_question'])
    expect(allow).not.toContain('exit_plan_mode')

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
    host.disposePlugin()
  })

  it('fails open, rolls back suppression, and leaves prompt untouched when restrict() throws', async () => {
    const host = createMockHost({ throwOnRestrict: true })
    await apply(host.ctx, Config())
    const agent = host.createAgent('session-fail-open')

    host.claimMessage(agent, '修复登录报错')
    expect(host.activeRestrictions.has('session-fail-open')).toBe(false)
    expect(host.activeSuppressions.has('session-fail-open')).toBe(false)
    expect(host.warnings.some((w) => w.includes('unable to restrict Turn-1 tools'))).toBe(true)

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
  })

  it('never throws inside serial agent/created listener even if runtime throws', async () => {
    const host = createMockHost()
    const brokenRuntime = {
      abiVersion: () => 2,
      coreVersion: () => '0.2.0',
      foldableEventTypes: () => ['user/message'],
      liveEventTypes: () => ['user/message'],
      projectionInit: () => ({ mode: null, promoted: false }),
      projectionApply: () => null,
      prepare: () => {
        throw new Error('synthetic prepare boom')
      },
      onSessionEvent: () => ({
        directive: {
          releaseRestriction: false,
          restrictAllow: null,
          suppressContexts: null,
          effectiveMode: null,
          fallbackReason: null,
        },
        needsFacts: false,
      }),
      reevaluate: () => ({
        releaseRestriction: false,
        restrictAllow: null,
        suppressContexts: null,
        effectiveMode: null,
        fallbackReason: null,
      }),
      reportRestrictFailed: () => ({
        releaseRestriction: false,
        restrictAllow: null,
        suppressContexts: null,
        effectiveMode: null,
        fallbackReason: null,
      }),
      disposeSession: () => ({
        releaseRestriction: false,
        restrictAllow: null,
        suppressContexts: null,
        effectiveMode: null,
        fallbackReason: null,
      }),
      assemblePrompt: () => null,
      dispose: () => {},
    }

    await applyWithRuntime(host.ctx, Config(), { runtime: brokenRuntime })
    const agent = host.createAgent('session-safe')
    expect(() => host.triggerCreated(agent)).not.toThrow()
    expect(host.warnings.some((w) => w.includes('agent/created failed'))).toBe(true)
    host.disposePlugin()
  })
})
